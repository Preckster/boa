pub(crate) mod pass;

use self::pass::{ConstantFolding, DeadCodeElimination, StrengthReduction};
use crate::Context;
use bitflags::bitflags;
use boa_ast::{
    Expression, StatementList,
    function::FormalParameterList,
    scope_analyzer::Rewrite,
    statement::Statement,
    visitor::{VisitWith, VisitorMut},
};
use std::{fmt, ops::ControlFlow};

bitflags! {
    /// Optimizer options.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct OptimizerOptions: u8 {
        /// Print statistics to `stdout`.
        const STATISTICS = 0b0000_0001;
        /// Apply constant folding optimization.
        const CONSTANT_FOLDING = 0b0000_0010;
        /// Apply strength reduction.
        const STRENGTH_REDUCTION = 0b0000_0100;
        /// Apply dead code elimination.
        const DEAD_CODE_ELIMINATION = 0b0000_1000;
        /// Apply all optimizations.
        const OPTIMIZE_ALL = Self::CONSTANT_FOLDING.bits()
            | Self::STRENGTH_REDUCTION.bits()
            | Self::DEAD_CODE_ELIMINATION.bits();
    }
}

/// The action to be performed after an optimization step.
#[derive(Debug)]
pub(crate) enum PassAction<T> {
    /// Keep the node, do nothing.
    Keep,
    /// The node was modified inplace.
    Modified,
    /// Replace the node.
    Replace(T),
}

/// Contains statistics about the optimizer execution.
#[derive(Debug, Default, Clone, Copy)]
pub struct OptimizerStatistics {
    /// Constant folding run count.
    pub constant_folding_run_count: usize,
    /// Constant folding pass count.
    pub constant_folding_pass_count: usize,
    /// Strength reduction run count.
    pub strength_reduction_run_count: usize,
    /// Strength reduction pass count.
    pub strength_reduction_pass_count: usize,
    /// Dead code elimination count.
    pub dead_code_elimination_count: usize,
}

impl fmt::Display for OptimizerStatistics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Optimizer {{")?;
        writeln!(
            f,
            "    constant folding: {} run(s), {} pass(es) ({} mutating, {} checking)",
            self.constant_folding_run_count,
            self.constant_folding_pass_count,
            self.constant_folding_pass_count
                .saturating_sub(self.constant_folding_run_count),
            self.constant_folding_run_count
        )?;
        writeln!(
            f,
            "    strength reduction: {} run(s), {} pass(es)",
            self.strength_reduction_run_count, self.strength_reduction_pass_count,
        )?;
        writeln!(
            f,
            "    dead code elimination: {} elimination(s)",
            self.dead_code_elimination_count,
        )?;
        writeln!(f, "}}")?;
        Ok(())
    }
}

/// This represents an AST optimizer.
#[derive(Debug)]
pub(crate) struct Optimizer<'context> {
    statistics: OptimizerStatistics,
    context: &'context mut Context,
    /// How many expressions the walk is inside.
    expression_depth: usize,
    /// Whether the whole expression at hand was folded or reduced somewhere.
    folded: bool,
    reduced: bool,
}

impl<'context> Optimizer<'context> {
    /// Create a optimizer.
    pub(crate) fn new(context: &'context mut Context) -> Self {
        Self {
            statistics: OptimizerStatistics::default(),
            context,
            expression_depth: 0,
            folded: false,
            reduced: false,
        }
    }

    /// Folds the constants at `expr`, whose parts are done already.
    fn fold(&mut self, expr: &mut Expression) -> bool {
        let mut changed = false;
        for _ in 0..Self::MAX_PASS_ITERATIONS {
            match ConstantFolding::fold_expression(expr, self.context) {
                PassAction::Keep => break,
                PassAction::Modified => {}
                PassAction::Replace(new) => *expr = new,
            }
            changed = true;
        }
        changed
    }

    /// Maximum number of rewrites of one node.
    /// This prevents infinite loops if a pass has a bug that keeps producing changes.
    const MAX_PASS_ITERATIONS: usize = 10;

    /// Reduces the strength of the operation at `expr`.
    fn reduce(expr: &mut Expression) -> bool {
        match StrengthReduction::reduce_expression(expr) {
            PassAction::Keep => false,
            PassAction::Modified => true,
            PassAction::Replace(new) => {
                *expr = new;
                true
            }
        }
    }

    /// Rewrites one expression whose parts are done already.
    fn rewrite_expression(&mut self, expr: &mut Expression) {
        let options = self.context.optimizer_options();
        if options.contains(OptimizerOptions::CONSTANT_FOLDING) {
            self.folded |= self.fold(expr);
        }
        if options.contains(OptimizerOptions::STRENGTH_REDUCTION) {
            self.reduced |= Self::reduce(expr);
        }
        if self.expression_depth == 0 {
            // A whole expression is done: what the statistics count.
            if options.contains(OptimizerOptions::CONSTANT_FOLDING) {
                self.statistics.constant_folding_run_count += 1;
                self.statistics.constant_folding_pass_count += 1 + usize::from(self.folded);
            }
            if options.contains(OptimizerOptions::STRENGTH_REDUCTION) {
                self.statistics.strength_reduction_run_count += 1;
                self.statistics.strength_reduction_pass_count += 1 + usize::from(self.reduced);
            }
            self.folded = false;
            self.reduced = false;
        }
    }

    /// Eliminates dead code at one statement whose parts are done already. A statement inside an
    /// expression (in the body of a function expression) is left as it is.
    fn rewrite_statement(&mut self, node: &mut Statement) {
        if self.expression_depth != 0
            || !self
                .context
                .optimizer_options()
                .contains(OptimizerOptions::DEAD_CODE_ELIMINATION)
        {
            return;
        }
        let action = match node {
            Statement::If(if_stmt) => DeadCodeElimination::try_eliminate_if(if_stmt),
            Statement::WhileLoop(while_loop) => {
                DeadCodeElimination::try_eliminate_while(while_loop)
            }
            Statement::ForLoop(for_loop) => DeadCodeElimination::try_eliminate_for(for_loop),
            _ => return,
        };
        if let PassAction::Replace(replacement) = action {
            *node = replacement;
            self.statistics.dead_code_elimination_count += 1;
        }
    }

    /// Prints the statistics if the options ask for them.
    pub(crate) fn report(&self) {
        #[allow(clippy::print_stdout)]
        if self
            .context
            .optimizer_options()
            .contains(OptimizerOptions::STATISTICS)
        {
            println!("{}", self.statistics);
        }
    }

    /// Apply optimizations inplace.
    pub(crate) fn apply(&mut self, statement_list: &mut StatementList) -> OptimizerStatistics {
        let _ = self.visit_statement_list_mut(statement_list);
        self.report();
        self.statistics
    }
}

/// The optimiser along the walk that gives the scopes their indices.
impl Rewrite for Optimizer<'_> {
    fn enter_expression(&mut self) {
        self.expression_depth += 1;
    }

    fn leave_expression(&mut self, node: &mut Expression) {
        self.expression_depth -= 1;
        self.rewrite_expression(node);
    }

    fn leave_statement(&mut self, node: &mut Statement) {
        self.rewrite_statement(node);
    }

    fn late_parameters(&mut self, parameters: &mut FormalParameterList) {
        let _ = self.visit_formal_parameter_list_mut(parameters);
    }
}

/// The optimiser on its own walk, for a tree that has its indices.
impl<'ast> VisitorMut<'ast> for Optimizer<'_> {
    type BreakTy = ();

    fn visit_expression_mut(&mut self, node: &'ast mut Expression) -> ControlFlow<Self::BreakTy> {
        self.enter_expression();
        node.visit_with_mut(self)?;
        self.leave_expression(node);
        ControlFlow::Continue(())
    }

    fn visit_statement_mut(&mut self, node: &'ast mut Statement) -> ControlFlow<Self::BreakTy> {
        node.visit_with_mut(self)?;
        self.rewrite_statement(node);
        ControlFlow::Continue(())
    }
}
