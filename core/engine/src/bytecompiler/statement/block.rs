use crate::bytecompiler::ByteCompiler;
use boa_ast::{Declaration, StatementListItem, declaration::LexicalDeclaration, statement::Block};

impl ByteCompiler<'_> {
    /// Compile a [`Block`] `boa_ast` node
    pub(crate) fn compile_block(&mut self, block: &Block, use_expr: bool) {
        let scope = self.push_declarative_scope(block.scope());
        self.block_declaration_instantiation(block);
        let list = block.statement_list();
        // One entry for each name that a `using` declaration of this block declares.
        let mut awaits = Vec::new();
        for item in list.statements() {
            if let StatementListItem::Declaration(declaration) = item
                && let Declaration::Lexical(lexical) = declaration.as_ref()
            {
                match lexical {
                    LexicalDeclaration::Using(names) => {
                        awaits.extend(names.as_ref().iter().map(|_| false));
                    }
                    LexicalDeclaration::AwaitUsing(names) => {
                        awaits.extend(names.as_ref().iter().map(|_| true));
                    }
                    LexicalDeclaration::Let(_) | LexicalDeclaration::Const(_) => {}
                }
            }
        }
        if awaits.is_empty() {
            self.compile_statement_list(list, use_expr, true);
        } else {
            self.compile_disposal_scope(&awaits, use_expr, |compiler, resources| {
                compiler.compile_statement_list_with(list, use_expr, true, resources);
            });
        }
        self.pop_declarative_scope(scope);
    }
}
