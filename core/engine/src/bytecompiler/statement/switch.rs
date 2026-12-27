use crate::bytecompiler::{ByteCompiler, Label, Register, ToJsString};
use boa_ast::{
    Declaration, Expression, StatementListItem,
    expression::{Identifier, literal::LiteralKind},
    operations::bound_names,
    scope::IdentifierReference,
    statement::{Case, Switch},
    visitor::{VisitWith, Visitor},
};
use boa_interner::Sym;
use rustc_hash::FxHashSet;
use std::{convert::Infallible, ops::ControlFlow};

/// With fewer cases than this, comparing them in turn costs no more than the table.
const TABLE_MIN_CASES: usize = 5;

/// The table of a switch whose cases are all integer literals that lie close together.
struct CaseTable {
    /// The value of the first entry.
    low: i32,
    /// For each value from `low` on, the first case that has it.
    entries: Vec<Option<usize>>,
}

impl CaseTable {
    /// `None` if the cases have to be compared one after the other: a condition is not an
    /// integer literal (evaluating it may do something), or a table would be mostly holes.
    fn new(cases: &[Case]) -> Option<Self> {
        let mut values = Vec::with_capacity(cases.len());
        for (index, case) in cases.iter().enumerate() {
            let Some(condition) = case.condition() else {
                continue;
            };
            let Expression::Literal(literal) = condition else {
                return None;
            };
            let LiteralKind::Int(value) = literal.kind() else {
                return None;
            };
            values.push((*value, index));
        }
        if values.len() < TABLE_MIN_CASES {
            return None;
        }

        let low = values.iter().map(|(value, _)| *value).min()?;
        let high = values.iter().map(|(value, _)| *value).max()?;
        let length = usize::try_from(i64::from(high) - i64::from(low) + 1).ok()?;
        if length > 2 * values.len() {
            return None;
        }

        let mut entries = vec![None; length];
        for (value, index) in values {
            let slot = usize::try_from(i64::from(value) - i64::from(low)).ok()?;
            entries[slot].get_or_insert(index);
        }
        Some(Self { low, entries })
    }
}

/// Collects every identifier in a node.
struct Identifiers<'a>(&'a mut FxHashSet<Sym>);

impl<'ast> Visitor<'ast> for Identifiers<'_> {
    type BreakTy = Infallible;

    fn visit_identifier(&mut self, node: &'ast Identifier) -> ControlFlow<Self::BreakTy> {
        self.0.insert(node.sym());
        ControlFlow::Continue(())
    }
}

/// The names that the `let`, `const` and `class` declarations of a case declare in the scope of
/// the switch.
fn declared_names(case: &Case) -> Vec<Sym> {
    let mut names = Vec::new();
    for item in case.body().statements() {
        if let StatementListItem::Declaration(declaration) = item {
            match declaration.as_ref() {
                Declaration::Lexical(lexical) => names.extend(bound_names(lexical)),
                Declaration::ClassDeclaration(class) => names.push(class.name().sym()),
                _ => {}
            }
        }
    }
    names
}

/// What a case of a switch declares.
struct CaseDeclarations {
    bindings: Vec<IdentifierReference>,
    /// Set to whether the case has run, if a later case may use a variable of it that is kept in
    /// a register.
    has_run: Option<Register>,
}

impl ByteCompiler<'_> {
    /// A jump to a later case goes past the declarations of the cases before it, the only way to
    /// code after a declaration that has not run. An environment knows which of its variables have
    /// a value, a register does not: this makes a register for each case that needs one to say so.
    fn case_declarations(&mut self, cases: &[Case]) -> Vec<CaseDeclarations> {
        let names: Vec<_> = cases.iter().map(declared_names).collect();
        // Nothing comes after the last case.
        if names.iter().rev().skip(1).all(Vec::is_empty) {
            return Vec::new();
        }

        let mut used_later = FxHashSet::default();
        let mut declarations = Vec::with_capacity(cases.len());
        for (case, names) in cases.iter().zip(names).rev() {
            let mut needs_register = false;
            let mut bindings = Vec::with_capacity(names.len());
            for name in names {
                let used = used_later.contains(&name);
                let name = name.to_js_string(self.interner());
                if let Some(binding) = self.lexical_scope.get_binding_reference(&name) {
                    needs_register |= used && binding.local();
                    bindings.push(binding);
                }
            }
            let has_run = needs_register.then(|| {
                let register = self.register_allocator.alloc_persistent();
                self.bytecode.emit_store_false(register.variable());
                register
            });
            declarations.push(CaseDeclarations { bindings, has_run });
            let _ = case.body().visit_with(&mut Identifiers(&mut used_later));
        }
        declarations.reverse();
        declarations
    }

    /// At the end of a case: the cases after it are reached from here or by a jump.
    fn leave_case(&mut self, declarations: CaseDeclarations) {
        if let Some(has_run) = &declarations.has_run {
            self.bytecode.emit_store_true(has_run.variable());
        }
        for binding in declarations.bindings {
            if let Some(register) = self.local_binding_registers.get(&binding) {
                if let Some(has_run) = &declarations.has_run {
                    self.declared_in_case.insert(*register, has_run.index());
                }
            } else {
                // The register with the value of a `const` is not set if the case has not run.
                self.const_binding_cache.remove(&binding.locator());
            }
        }
    }

    /// Emit the jumps of a switch that compares `value` with one case after the other.
    /// Returns for each case the jumps that lead to its body, and the jump to the default.
    fn compare_cases(&mut self, value: &Register, cases: &[Case]) -> (Vec<Vec<Label>>, Vec<Label>) {
        let condition = self.register_allocator.alloc();

        let mut labels = Vec::with_capacity(cases.len());
        for case in cases {
            // If it does not have a condition it is the default case.
            labels.push(if let Some(cond) = case.condition() {
                self.compile_expr(cond, &condition);
                vec![self.case(value, &condition)]
            } else {
                Vec::new()
            });
        }

        self.register_allocator.dealloc(condition);

        (labels, vec![self.jump()])
    }

    /// Emit the jumps of a switch with a table: one `Jump` for each entry right after the
    /// `SwitchTable`, and one more for every other value. Returns as [`Self::compare_cases`].
    fn table_cases(
        &mut self,
        value: &Register,
        table: &CaseTable,
        cases: usize,
    ) -> (Vec<Vec<Label>>, Vec<Label>) {
        self.bytecode.emit_switch_table(
            value.variable(),
            table.low,
            u32::try_from(table.entries.len()).expect("bounded by twice the number of cases"),
        );

        let mut labels: Vec<Vec<Label>> = (0..cases).map(|_| Vec::new()).collect();
        let mut default = Vec::new();
        for entry in &table.entries {
            let jump = self.jump();
            match entry {
                Some(case) => labels[*case].push(jump),
                None => default.push(jump),
            }
        }
        default.push(self.jump());

        (labels, default)
    }

    /// Compile a [`Switch`] `boa_ast` node
    pub(crate) fn compile_switch(&mut self, switch: &Switch, use_expr: bool) {
        let value = self.register_allocator.alloc();
        self.compile_expr(switch.val(), &value);
        let outer_scope = self.push_declarative_scope(switch.scope());

        self.block_declaration_instantiation(switch);
        let mut declarations = self.case_declarations(switch.cases()).into_iter();

        let start_address = self.next_opcode_location();
        self.push_switch_control_info(None, start_address, use_expr);

        let (labels, default_labels) = match CaseTable::new(switch.cases()) {
            Some(table) => self.table_cases(&value, &table, switch.cases().len()),
            None => self.compare_cases(&value, switch.cases()),
        };

        self.register_allocator.dealloc(value);

        let mut default_labels = Some(default_labels);
        for (labels, case) in labels.into_iter().zip(switch.cases()) {
            for label in labels {
                self.patch_jump(label);
            }
            if case.condition().is_none() {
                for label in default_labels.take().into_iter().flatten() {
                    self.patch_jump(label);
                }
            }

            self.compile_statement_list(case.body(), use_expr, true);
            if let Some(declarations) = declarations.next() {
                self.leave_case(declarations);
            }
        }

        for label in default_labels.into_iter().flatten() {
            self.patch_jump(label);
        }

        self.pop_switch_control_info();
        self.pop_declarative_scope(outer_scope);
    }
}
