//! Small arrays that never leave their function: each element gets a register, and no array is made.
//!
//! `k = [b, a], k[1] - k[0]` is compiled as if `k[0]` and `k[1]` were variables of the function.
//!
//! This file belongs to the topic `arrays-in-registers` of the Preckster fork of Boa (see `PRECK.md`). It is
//! not part of Boa 0.22.0.
//!
//! # Which arrays
//!
//! A variable is treated so if no script can tell the difference:
//!
//! - It gets its value from one array literal without holes and spreads, and nobody reads the value of that
//!   assignment.
//! - Every other use is `k[i]`, read or written, where `i` is an integer that the compiler knows and that the
//!   literal has an element for. So no prototype is ever asked, and the length stays. Not `delete k[i]`, and
//!   not `k[i]()`, which hands the array on as `this`.
//! - The literal has been evaluated to its end before each use, on every way that leads there ([`Uses`]).
//! - The variable lives in a register: no function inside and no `eval` sees it. That is known when the literal
//!   is compiled ([`ByteCompiler::keep_array`]). It is no parameter either, and the function has no `with`.

use super::{ByteCompiler, Register, ToJsString};
use boa_ast::{
    Declaration, Expression, Statement, StatementListItem,
    declaration::{Binding, LexicalDeclaration, VarDeclaration, Variable},
    expression::{
        Call, Identifier, New, Optional, TaggedTemplate,
        access::{PropertyAccess, PropertyAccessField},
        literal::ObjectMethodDefinition,
        operator::{
            Assign, Binary, Conditional, Unary, Update,
            assign::{AssignOp, AssignTarget},
            binary::BinaryOp,
            unary::UnaryOp,
            update::UpdateTarget,
        },
    },
    function::{
        ArrowFunction, AsyncArrowFunction, AsyncFunctionDeclaration, AsyncFunctionExpression,
        AsyncGeneratorDeclaration, AsyncGeneratorExpression, ClassDeclaration, ClassExpression,
        FormalParameterList, FunctionBody, FunctionDeclaration, FunctionExpression,
        GeneratorDeclaration, GeneratorExpression,
    },
    operations::bound_names,
    property::PropertyName,
    scope::Scope,
    statement::{
        Block, If, Labelled, Switch, Try, With,
        iteration::{DoWhileLoop, ForInLoop, ForLoop, ForLoopInitializer, ForOfLoop, WhileLoop},
    },
    visitor::{VisitWith, Visitor},
};
use boa_interner::Sym;
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::ControlFlow;

/// The most elements of one array that is kept so.
const MOST_ELEMENTS: usize = 16;

/// The most registers that a function gets for elements. Each makes every call of it a little dearer.
const MOST_REGISTERS: usize = 64;

/// How deep an index is looked into, see [`ByteCompiler::known_integer`].
const INDEX_DEPTH: u32 = 16;

/// The variables of a function whose arrays are kept in registers.
#[derive(Debug, Default)]
pub(super) struct KeptArrays {
    /// The registers of the elements, once the literal has been compiled.
    variables: FxHashMap<Sym, Option<Box<[u32]>>>,
    /// How many registers all of them have.
    registers: usize,
}

/// The elements of an array literal that can be kept: a few, without holes and spreads.
fn elements(value: &Expression) -> Option<impl Iterator<Item = &Expression>> {
    let Expression::ArrayLiteral(literal) = value.flatten() else {
        return None;
    };
    let elements = literal.as_ref();
    let fits = (1..=MOST_ELEMENTS).contains(&elements.len())
        && elements
            .iter()
            .all(|element| !matches!(element, None | Some(Expression::Spread(_))));
    fits.then(|| elements.iter().flatten())
}

/// The variable `k` and the index of `k[index]`.
fn element_access(access: &PropertyAccess) -> Option<(Identifier, &Expression)> {
    let PropertyAccess::Simple(access) = access else {
        return None;
    };
    let (Expression::Identifier(name), PropertyAccessField::Expr(index)) =
        (access.target(), access.field())
    else {
        return None;
    };
    Some((*name, index))
}

impl ByteCompiler<'_> {
    /// Finds the variables of a function whose arrays can be kept in registers. To be called when the variables
    /// are declared and nothing of the body has been compiled.
    pub(super) fn find_kept_arrays(
        &mut self,
        parameters: &FormalParameterList,
        body: &FunctionBody,
        scope: &Scope,
    ) {
        let mut literals = Literals::default();
        let _ = body.visit_with(&mut literals);
        let mut lengths: FxHashMap<Sym, usize> = literals
            .0
            .into_iter()
            .filter_map(|(name, length)| Some((name, length?)))
            .collect();
        if lengths.is_empty() {
            return;
        }
        // A parameter can be read through `arguments` too.
        for name in bound_names(parameters) {
            lengths.remove(&name);
        }
        lengths.remove(&Sym::ARGUMENTS);
        if lengths.is_empty() {
            return;
        }

        let mut uses = Uses {
            compiler: self,
            scope,
            body,
            declared: None,
            lengths,
            made: Vec::new(),
            in_class: false,
        };
        let _ = body.visit_with(&mut uses);
        let variables = uses.lengths.into_keys().map(|name| (name, None)).collect();
        self.kept_arrays.variables = variables;
    }

    /// Compiles `name = value`, whose own result nobody reads, or the declaration of `name` with this value, if
    /// it is the literal of an array that is kept in registers. Returns whether it is; if not, nothing is
    /// compiled.
    pub(super) fn keep_array(
        &mut self,
        name: Identifier,
        value: &Expression,
        declaration: bool,
    ) -> bool {
        let known = match self.kept_arrays.variables.get(&name.sym()) {
            None => return false,
            Some(registers) => registers.clone(),
        };
        let Some(elements) = elements(value) else {
            return false;
        };
        let elements: Vec<_> = elements.collect();

        // The registers are there if this is compiled a second time, as the condition of a loop may be.
        let registers = if let Some(registers) = known {
            registers
        } else {
            if self.kept_arrays.registers + elements.len() > MOST_REGISTERS
                || !self.is_free_for_registers(name, declaration)
            {
                self.kept_arrays.variables.remove(&name.sym());
                return false;
            }
            self.kept_arrays.registers += elements.len();
            elements
                .iter()
                .map(|_| self.register_allocator.alloc_persistent().index())
                .collect()
        };
        // Straight into the registers: nothing reads them before the last element is there.
        for (element, register) in elements.into_iter().zip(&registers) {
            self.compile_expr(element, &Register::persistent(*register));
        }
        self.kept_arrays
            .variables
            .insert(name.sym(), Some(registers));
        true
    }

    /// Whether only this function sees the variable, and it can be set here.
    fn is_free_for_registers(&mut self, name: Identifier, declaration: bool) -> bool {
        if !declaration {
            // Not before its `let`, which has to throw, and not the name of a function expression.
            return self.assignable_register(name).is_some();
        }
        let name = name.to_js_string(self.interner());
        let binding = self.lexical_scope.get_identifier_reference(name);
        binding.local() && !binding.is_global_object()
    }

    /// The register of the element that `access` stands for, if its array is kept in registers.
    pub(super) fn element_register(&mut self, access: &PropertyAccess) -> Option<u32> {
        if self.kept_arrays.variables.is_empty() {
            return None;
        }
        let (name, index) = element_access(access)?;
        if self.kept_arrays.variables.get(&name.sym())?.is_none() {
            // No register was filled yet, so it has to be a real array. Every use comes after the literal.
            debug_assert!(false, "an element is used before its array is made");
            self.kept_arrays.variables.remove(&name.sym());
            return None;
        }
        let index = self.known_integer_in(index, &self.lexical_scope, INDEX_DEPTH);
        let registers = self.kept_arrays.variables.get(&name.sym())?.as_ref()?;
        let register = index
            .and_then(|index| registers.get(usize::try_from(index).ok()?))
            .expect("the index was known when the function was looked through");
        Some(*register)
    }
}

/// Visitor functions that do not look into what they get.
macro_rules! skip {
    ($($name:ident: $node:ident),* $(,)?) => {
        $(
            fn $name(&mut self, _: &'ast $node) -> ControlFlow<()> {
                ControlFlow::Continue(())
            }
        )*
    };
}

/// Finds the variables that get an array literal, with its length, or `None` if they get more than one.
#[derive(Default)]
struct Literals(FxHashMap<Sym, Option<usize>>);

impl Literals {
    fn note(&mut self, name: Identifier, value: &Expression) {
        if let Some(elements) = elements(value) {
            let length = elements.count();
            self.0
                .entry(name.sym())
                .and_modify(|length| *length = None)
                .or_insert(Some(length));
        }
    }
}

impl<'ast> Visitor<'ast> for Literals {
    type BreakTy = ();

    skip! {
        visit_function_expression: FunctionExpression,
        visit_function_declaration: FunctionDeclaration,
        visit_generator_expression: GeneratorExpression,
        visit_generator_declaration: GeneratorDeclaration,
        visit_async_function_expression: AsyncFunctionExpression,
        visit_async_function_declaration: AsyncFunctionDeclaration,
        visit_async_generator_expression: AsyncGeneratorExpression,
        visit_async_generator_declaration: AsyncGeneratorDeclaration,
        visit_arrow_function: ArrowFunction,
        visit_async_arrow_function: AsyncArrowFunction,
        visit_object_method_definition: ObjectMethodDefinition,
        visit_class_expression: ClassExpression,
        visit_class_declaration: ClassDeclaration,
    }

    fn visit_variable(&mut self, node: &'ast Variable) -> ControlFlow<()> {
        if let (Binding::Identifier(name), Some(value)) = (node.binding(), node.init()) {
            self.note(*name, value);
        }
        node.visit_with(self)
    }

    fn visit_assign(&mut self, node: &'ast Assign) -> ControlFlow<()> {
        if let (AssignOp::Assign, AssignTarget::Identifier(name)) = (node.op(), node.lhs()) {
            self.note(*name, node.rhs());
        }
        node.visit_with(self)
    }
}

/// Collects every name that a function declares, also in its blocks and classes.
#[derive(Default)]
struct Declared(FxHashSet<Sym>);

impl Declared {
    fn note(&mut self, name: Identifier) -> ControlFlow<()> {
        self.0.insert(name.sym());
        ControlFlow::Continue(())
    }
}

impl<'ast> Visitor<'ast> for Declared {
    type BreakTy = ();

    skip! {
        visit_function_expression: FunctionExpression,
        visit_generator_expression: GeneratorExpression,
        visit_async_function_expression: AsyncFunctionExpression,
        visit_async_generator_expression: AsyncGeneratorExpression,
        visit_arrow_function: ArrowFunction,
        visit_async_arrow_function: AsyncArrowFunction,
        visit_object_method_definition: ObjectMethodDefinition,
    }

    fn visit_binding(&mut self, node: &'ast Binding) -> ControlFlow<()> {
        self.0.extend(bound_names(node));
        node.visit_with(self)
    }

    fn visit_function_declaration(&mut self, node: &'ast FunctionDeclaration) -> ControlFlow<()> {
        self.note(node.name())
    }

    fn visit_generator_declaration(&mut self, node: &'ast GeneratorDeclaration) -> ControlFlow<()> {
        self.note(node.name())
    }

    fn visit_async_function_declaration(
        &mut self,
        node: &'ast AsyncFunctionDeclaration,
    ) -> ControlFlow<()> {
        self.note(node.name())
    }

    fn visit_async_generator_declaration(
        &mut self,
        node: &'ast AsyncGeneratorDeclaration,
    ) -> ControlFlow<()> {
        self.note(node.name())
    }

    fn visit_class_expression(&mut self, node: &'ast ClassExpression) -> ControlFlow<()> {
        if let Some(name) = node.name() {
            self.note(name)?;
        }
        node.visit_with(self)
    }

    fn visit_class_declaration(&mut self, node: &'ast ClassDeclaration) -> ControlFlow<()> {
        self.note(node.name())?;
        node.visit_with(self)
    }
}

/// Stops at a name that is one of these.
struct NameOf<'a>(&'a FxHashSet<Sym>);

impl<'ast> Visitor<'ast> for NameOf<'_> {
    type BreakTy = ();

    fn visit_identifier(&mut self, node: &'ast Identifier) -> ControlFlow<()> {
        if self.0.contains(&node.sym()) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }
}

/// Goes through a function in the order in which it is evaluated, and takes out each variable that is used in
/// another way than as `k[i]` after its literal.
///
/// `made` are the variables whose literal has surely been evaluated to its end. What may be left out, or left
/// early by a jump or an exception, adds nothing to it for the code after it ([`Uses::perhaps`]). So the end of
/// a literal in `made` lies on every way to this place. It follows that the literal was not begun a second time
/// and left in the middle on the way here: the same way without the first time would not pass its end.
///
/// Whatever this does not know falls to `visit_identifier`, which takes the variable out.
struct Uses<'a, 'c, 'ast> {
    compiler: &'a ByteCompiler<'c>,
    scope: &'a Scope,
    body: &'ast FunctionBody,
    /// Every name that the function declares. Looked for when an index has a name in it.
    declared: Option<Declared>,
    /// The variables that are left, and how many elements they have.
    lengths: FxHashMap<Sym, usize>,
    made: Vec<Sym>,
    /// A class has scopes and functions of its own: every use inside takes the variable out.
    in_class: bool,
}

impl<'ast> Uses<'_, '_, 'ast> {
    fn take_out(&mut self, name: Sym) -> ControlFlow<()> {
        if self.lengths.remove(&name).is_some() && self.lengths.is_empty() {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }

    /// Goes through something that may not be evaluated to its end before what comes after it.
    fn perhaps(&mut self, look: impl FnOnce(&mut Self) -> ControlFlow<()>) -> ControlFlow<()> {
        let made = self.made.clone();
        look(self)?;
        self.made = made;
        ControlFlow::Continue(())
    }

    /// These names stand for other variables from here on.
    fn forget(&mut self, names: &[Sym]) {
        self.made.retain(|made| !names.contains(made));
    }

    /// Looks at a read or a write of a property.
    fn access(&mut self, access: &'ast PropertyAccess) -> ControlFlow<()> {
        if !self.in_class
            && let Some((name, index)) = element_access(access)
            && let Some(length) = self.lengths.get(&name.sym()).copied()
            && self.made.contains(&name.sym())
            && let Some(index) = self.index(index)
            && index < length
        {
            return ControlFlow::Continue(());
        }
        self.visit_property_access(access)
    }

    /// The value of an index, if it is the same wherever it stands in the function.
    fn index(&mut self, index: &'ast Expression) -> Option<usize> {
        let value = self
            .compiler
            .known_integer_in(index, self.scope, INDEX_DEPTH)?;
        if !matches!(index, Expression::Literal(_)) {
            let body = self.body;
            let declared = self.declared.get_or_insert_with(|| {
                let mut declared = Declared::default();
                let _ = body.visit_with(&mut declared);
                declared
            });
            if index.visit_with(&mut NameOf(&declared.0)).is_break() {
                return None;
            }
        }
        usize::try_from(value).ok()
    }

    /// Takes the variable of `k[i]` out where the array would be handed on, or changed in another way than by a
    /// write.
    fn no_element(&mut self, expr: &Expression) -> ControlFlow<()> {
        if let Expression::PropertyAccess(access) = expr.flatten()
            && let Some((name, _)) = element_access(access)
        {
            return self.take_out(name.sym());
        }
        ControlFlow::Continue(())
    }

    /// Looks at `name = value`. Returns `None` if this is not the literal of one of the variables.
    fn literal(&mut self, name: Identifier, value: &'ast Expression) -> Option<ControlFlow<()>> {
        if self.in_class || !self.lengths.contains_key(&name.sym()) {
            return None;
        }
        for element in elements(value)? {
            if self.visit_expression(element).is_break() {
                return Some(ControlFlow::Break(()));
            }
        }
        self.made.push(name.sym());
        Some(ControlFlow::Continue(()))
    }

    /// Looks at an expression whose result nobody reads.
    fn unread(&mut self, expr: &'ast Expression) -> ControlFlow<()> {
        match expr {
            Expression::Parenthesized(inner) => {
                boa_ast::stack::with_room(|| self.unread(inner.expression()))
            }
            Expression::Binary(binary) if binary.op() == BinaryOp::Comma => {
                boa_ast::stack::with_room(|| {
                    self.unread(binary.lhs())?;
                    self.unread(binary.rhs())
                })
            }
            Expression::Assign(assign) => {
                if assign.op() == AssignOp::Assign
                    && let AssignTarget::Identifier(name) = assign.lhs()
                    && let Some(done) = self.literal(*name, assign.rhs())
                {
                    return done;
                }
                self.visit_expression(expr)
            }
            _ => self.visit_expression(expr),
        }
    }

    fn variables(&mut self, variables: &'ast [Variable]) -> ControlFlow<()> {
        for variable in variables {
            match (variable.binding(), variable.init()) {
                // `var k;` does nothing, and before `let k;` its array cannot have been made.
                (Binding::Identifier(_), None) if !self.in_class => {}
                (Binding::Identifier(name), None) => self.visit_identifier(name)?,
                (Binding::Identifier(name), Some(value)) => {
                    if let Some(done) = self.literal(*name, value) {
                        done?;
                    } else {
                        self.visit_expression(value)?;
                        self.visit_identifier(name)?;
                    }
                }
                (Binding::Pattern(pattern), value) => {
                    if let Some(value) = value {
                        self.visit_expression(value)?;
                    }
                    self.perhaps(|this| this.visit_pattern(pattern))?;
                }
            }
        }
        ControlFlow::Continue(())
    }

    /// Looks at a function inside: only at its name, because a variable that it uses has no register. In a class
    /// everything is looked at.
    fn function<N: VisitWith>(
        &mut self,
        name: Option<Identifier>,
        node: &'ast N,
    ) -> ControlFlow<()> {
        if self.in_class {
            return node.visit_with(self);
        }
        name.map_or(ControlFlow::Continue(()), |name| self.take_out(name.sym()))
    }

    fn class<N: VisitWith>(&mut self, node: &'ast N) -> ControlFlow<()> {
        let around = std::mem::replace(&mut self.in_class, true);
        node.visit_with(self)?;
        self.in_class = around;
        ControlFlow::Continue(())
    }
}

/// The names that the `let`, `const`, `using` and `class` declarations of a list declare.
fn declared_in(items: &[StatementListItem]) -> Vec<Sym> {
    let mut names = Vec::new();
    for item in items {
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

impl<'ast> Visitor<'ast> for Uses<'_, '_, 'ast> {
    type BreakTy = ();

    fn visit_identifier(&mut self, node: &'ast Identifier) -> ControlFlow<()> {
        self.take_out(node.sym())
    }

    // The name of a property is not that of a variable.
    fn visit_property_access_field(&mut self, node: &'ast PropertyAccessField) -> ControlFlow<()> {
        match node {
            PropertyAccessField::Const(_) => ControlFlow::Continue(()),
            PropertyAccessField::Expr(key) => self.visit_expression(key),
        }
    }

    fn visit_property_name(&mut self, node: &'ast PropertyName) -> ControlFlow<()> {
        match node {
            PropertyName::Literal(_) => ControlFlow::Continue(()),
            PropertyName::Computed(key) => self.visit_expression(key),
        }
    }

    fn visit_statement(&mut self, node: &'ast Statement) -> ControlFlow<()> {
        match node {
            Statement::Expression(expr) => self.unread(expr),
            _ => node.visit_with(self),
        }
    }

    fn visit_expression(&mut self, node: &'ast Expression) -> ControlFlow<()> {
        match node {
            Expression::PropertyAccess(access) => boa_ast::stack::with_room(|| self.access(access)),
            _ => node.visit_with(self),
        }
    }

    fn visit_var_declaration(&mut self, node: &'ast VarDeclaration) -> ControlFlow<()> {
        self.variables(node.0.as_ref())
    }

    fn visit_lexical_declaration(&mut self, node: &'ast LexicalDeclaration) -> ControlFlow<()> {
        match node {
            LexicalDeclaration::Let(list) | LexicalDeclaration::Const(list) => {
                self.variables(list.as_ref())
            }
            // Its value is used at the end of the block.
            LexicalDeclaration::Using(_) | LexicalDeclaration::AwaitUsing(_) => {
                node.visit_with(self)
            }
        }
    }

    fn visit_assign(&mut self, node: &'ast Assign) -> ControlFlow<()> {
        match node.lhs() {
            AssignTarget::Pattern(pattern) => {
                self.visit_expression(node.rhs())?;
                return self.perhaps(|this| this.visit_pattern(pattern));
            }
            AssignTarget::Access(access) => self.access(access)?,
            target => self.visit_assign_target(target)?,
        }
        if matches!(
            node.op(),
            AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce
        ) {
            self.perhaps(|this| this.visit_expression(node.rhs()))
        } else {
            self.visit_expression(node.rhs())
        }
    }

    fn visit_update(&mut self, node: &'ast Update) -> ControlFlow<()> {
        match node.target() {
            UpdateTarget::PropertyAccess(access) => self.access(access),
            _ => node.visit_with(self),
        }
    }

    fn visit_unary(&mut self, node: &'ast Unary) -> ControlFlow<()> {
        if node.op() == UnaryOp::Delete {
            self.no_element(node.target())?;
        }
        node.visit_with(self)
    }

    fn visit_binary(&mut self, node: &'ast Binary) -> ControlFlow<()> {
        match node.op() {
            BinaryOp::Comma => {
                self.unread(node.lhs())?;
                self.visit_expression(node.rhs())
            }
            BinaryOp::Logical(_) => {
                self.visit_expression(node.lhs())?;
                self.perhaps(|this| this.visit_expression(node.rhs()))
            }
            _ => node.visit_with(self),
        }
    }

    fn visit_conditional(&mut self, node: &'ast Conditional) -> ControlFlow<()> {
        self.visit_expression(node.condition())?;
        self.perhaps(|this| this.visit_expression(node.if_true()))?;
        self.perhaps(|this| this.visit_expression(node.if_false()))
    }

    fn visit_call(&mut self, node: &'ast Call) -> ControlFlow<()> {
        if let Expression::Identifier(name) = node.function().flatten()
            && name.sym() == Sym::EVAL
        {
            // It can see and change every variable.
            self.lengths.clear();
            return ControlFlow::Break(());
        }
        self.no_element(node.function())?;
        node.visit_with(self)
    }

    fn visit_new(&mut self, node: &'ast New) -> ControlFlow<()> {
        // `new k[i]()` has another `this`.
        self.visit_expression(node.constructor())?;
        for argument in node.arguments() {
            self.visit_expression(argument)?;
        }
        ControlFlow::Continue(())
    }

    fn visit_tagged_template(&mut self, node: &'ast TaggedTemplate) -> ControlFlow<()> {
        self.no_element(node.tag())?;
        node.visit_with(self)
    }

    fn visit_optional(&mut self, node: &'ast Optional) -> ControlFlow<()> {
        // `k[i]?.()` is a call too.
        self.no_element(node.target())?;
        self.visit_expression(node.target())?;
        self.perhaps(|this| {
            for operation in node.chain() {
                this.visit_optional_operation(operation)?;
            }
            ControlFlow::Continue(())
        })
    }

    fn visit_if(&mut self, node: &'ast If) -> ControlFlow<()> {
        self.visit_expression(node.cond())?;
        self.perhaps(|this| this.visit_statement(node.body()))?;
        if let Some(other) = node.else_node() {
            self.perhaps(|this| this.visit_statement(other))?;
        }
        ControlFlow::Continue(())
    }

    fn visit_block(&mut self, node: &'ast Block) -> ControlFlow<()> {
        let names = declared_in(node.statement_list().statements());
        self.forget(&names);
        node.visit_with(self)?;
        self.forget(&names);
        ControlFlow::Continue(())
    }

    fn visit_while_loop(&mut self, node: &'ast WhileLoop) -> ControlFlow<()> {
        self.visit_expression(node.condition())?;
        self.perhaps(|this| this.visit_statement(node.body()))
    }

    fn visit_do_while_loop(&mut self, node: &'ast DoWhileLoop) -> ControlFlow<()> {
        self.perhaps(|this| this.visit_statement(node.body()))?;
        self.perhaps(|this| this.visit_expression(node.cond()))
    }

    fn visit_for_loop(&mut self, node: &'ast ForLoop) -> ControlFlow<()> {
        let mut names = Vec::new();
        match node.init() {
            Some(ForLoopInitializer::Expression(expr)) => self.unread(expr)?,
            Some(ForLoopInitializer::Var(variables)) => self.visit_var_declaration(variables)?,
            Some(ForLoopInitializer::Lexical(lexical)) => {
                names = bound_names(lexical.declaration());
                self.forget(&names);
                self.visit_lexical_declaration(lexical.declaration())?;
            }
            None => {}
        }
        if let Some(condition) = node.condition() {
            self.visit_expression(condition)?;
        }
        self.perhaps(|this| this.visit_statement(node.body()))?;
        if let Some(last) = node.final_expr() {
            self.perhaps(|this| this.unread(last))?;
        }
        self.forget(&names);
        ControlFlow::Continue(())
    }

    fn visit_for_in_loop(&mut self, node: &'ast ForInLoop) -> ControlFlow<()> {
        self.visit_expression(node.target())?;
        self.perhaps(|this| {
            this.visit_iterable_loop_initializer(node.initializer())?;
            this.visit_statement(node.body())
        })
    }

    fn visit_for_of_loop(&mut self, node: &'ast ForOfLoop) -> ControlFlow<()> {
        self.visit_expression(node.iterable())?;
        self.perhaps(|this| {
            this.visit_iterable_loop_initializer(node.initializer())?;
            this.visit_statement(node.body())
        })
    }

    fn visit_switch(&mut self, node: &'ast Switch) -> ControlFlow<()> {
        self.visit_expression(node.val())?;
        self.perhaps(|this| {
            for case in node.cases() {
                this.forget(&declared_in(case.body().statements()));
            }
            for case in node.cases() {
                if let Some(condition) = case.condition() {
                    this.perhaps(|this| this.visit_expression(condition))?;
                }
                this.perhaps(|this| this.visit_statement_list(case.body()))?;
            }
            ControlFlow::Continue(())
        })
    }

    fn visit_labelled(&mut self, node: &'ast Labelled) -> ControlFlow<()> {
        self.perhaps(|this| node.visit_with(this))
    }

    fn visit_try(&mut self, node: &'ast Try) -> ControlFlow<()> {
        self.perhaps(|this| this.visit_block(node.block()))?;
        if let Some(catch) = node.catch() {
            self.perhaps(|this| this.visit_catch(catch))?;
        }
        if let Some(finally) = node.finally() {
            self.perhaps(|this| this.visit_finally(finally))?;
        }
        ControlFlow::Continue(())
    }

    fn visit_with(&mut self, _: &'ast With) -> ControlFlow<()> {
        // Its object can stand before every variable.
        self.lengths.clear();
        ControlFlow::Break(())
    }

    fn visit_function_expression(&mut self, node: &'ast FunctionExpression) -> ControlFlow<()> {
        self.function(None, node)
    }

    fn visit_generator_expression(&mut self, node: &'ast GeneratorExpression) -> ControlFlow<()> {
        self.function(None, node)
    }

    fn visit_async_function_expression(
        &mut self,
        node: &'ast AsyncFunctionExpression,
    ) -> ControlFlow<()> {
        self.function(None, node)
    }

    fn visit_async_generator_expression(
        &mut self,
        node: &'ast AsyncGeneratorExpression,
    ) -> ControlFlow<()> {
        self.function(None, node)
    }

    fn visit_arrow_function(&mut self, node: &'ast ArrowFunction) -> ControlFlow<()> {
        self.function(None, node)
    }

    fn visit_async_arrow_function(&mut self, node: &'ast AsyncArrowFunction) -> ControlFlow<()> {
        self.function(None, node)
    }

    fn visit_function_declaration(&mut self, node: &'ast FunctionDeclaration) -> ControlFlow<()> {
        self.function(Some(node.name()), node)
    }

    fn visit_generator_declaration(&mut self, node: &'ast GeneratorDeclaration) -> ControlFlow<()> {
        self.function(Some(node.name()), node)
    }

    fn visit_async_function_declaration(
        &mut self,
        node: &'ast AsyncFunctionDeclaration,
    ) -> ControlFlow<()> {
        self.function(Some(node.name()), node)
    }

    fn visit_async_generator_declaration(
        &mut self,
        node: &'ast AsyncGeneratorDeclaration,
    ) -> ControlFlow<()> {
        self.function(Some(node.name()), node)
    }

    fn visit_object_method_definition(
        &mut self,
        node: &'ast ObjectMethodDefinition,
    ) -> ControlFlow<()> {
        if self.in_class {
            return node.visit_with(self);
        }
        self.visit_property_name(node.name())
    }

    fn visit_class_expression(&mut self, node: &'ast ClassExpression) -> ControlFlow<()> {
        self.class(node)
    }

    fn visit_class_declaration(&mut self, node: &'ast ClassDeclaration) -> ControlFlow<()> {
        self.class(node)
    }
}
