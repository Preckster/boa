use crate::{
    JsString,
    bytecompiler::{Access, ByteCompiler, FunctionSpec, MethodKind, Register, ToJsString},
    property::PropertyKey,
    vm::{Constant, LiteralKeys},
};
use boa_ast::{
    Expression,
    expression::literal::{ObjectLiteral, PropertyDefinition},
    property::{MethodDefinitionKind, PropertyName},
};
use boa_interner::Sym;
use rustc_hash::FxHashSet;
use thin_vec::ThinVec;

impl ByteCompiler<'_> {
    pub(crate) fn compile_object_literal(&mut self, literal: &ObjectLiteral, dst: &Register) {
        // The first properties are in the object from the start and only get their values.
        let names = self.first_names(literal);
        let known = names.len();
        if names.is_empty() {
            self.bytecode.emit_store_empty_object(dst.variable());
        } else {
            let index = self.constants.len() as u32;
            let keys = Box::new(LiteralKeys::new(names));
            self.constants.push(Constant::Keys(keys));
            self.bytecode
                .emit_store_object_with_keys(dst.variable(), index.into());
        }

        for (place, property) in literal.properties().iter().enumerate() {
            if place < known {
                let value = self.compile_plain_property(property, dst);
                self.bytecode.emit_initialize_own_property(
                    dst.variable(),
                    value.variable(),
                    (place as u32).into(),
                );
                self.register_allocator.dealloc(value);
                continue;
            }
            match property {
                PropertyDefinition::IdentifierReference(ident) => {
                    let value = self.register_allocator.alloc();
                    self.access_get(Access::Variable { name: *ident }, &value);
                    let index = self.get_or_insert_name(ident.sym());
                    self.bytecode.emit_define_own_property_by_name(
                        dst.variable(),
                        value.variable(),
                        index.into(),
                    );
                    self.register_allocator.dealloc(value);
                }
                PropertyDefinition::Property(name, expr) => match name {
                    PropertyName::Literal(name) => {
                        let value = self.register_allocator.alloc();
                        self.compile_expr(expr, &value);
                        if *name == Sym::__PROTO__ && !self.json_parse {
                            self.bytecode
                                .emit_set_prototype(dst.variable(), value.variable());
                        } else {
                            let index = self.get_or_insert_name(name.sym());
                            self.bytecode.emit_define_own_property_by_name(
                                dst.variable(),
                                value.variable(),
                                index.into(),
                            );
                        }
                        self.register_allocator.dealloc(value);
                    }
                    PropertyName::Computed(name_node) => {
                        let key = self.register_allocator.alloc();
                        self.compile_expr(name_node, &key);
                        self.bytecode
                            .emit_to_property_key(key.variable(), key.variable());
                        let function = self.register_allocator.alloc();
                        self.compile_expr(expr, &function);
                        if expr.is_anonymous_function_definition() {
                            self.bytecode.emit_set_function_name(
                                function.variable(),
                                key.variable(),
                                0u32.into(),
                            );
                        }
                        self.bytecode.emit_define_own_property_by_value(
                            function.variable(),
                            key.variable(),
                            dst.variable(),
                        );
                        self.register_allocator.dealloc(key);
                        self.register_allocator.dealloc(function);
                    }
                },
                PropertyDefinition::MethodDefinition(m) => {
                    let kind = match m.kind() {
                        MethodDefinitionKind::Get => MethodKind::Get,
                        MethodDefinitionKind::Set => MethodKind::Set,
                        _ => MethodKind::Ordinary,
                    };
                    match m.name() {
                        PropertyName::Literal(name) => {
                            let method = self.object_method((&**m).into(), kind);
                            self.bytecode
                                .emit_set_home_object(method.variable(), dst.variable());
                            let index = self.get_or_insert_name(name.sym());
                            match kind {
                                MethodKind::Get => self.bytecode.emit_set_property_getter_by_name(
                                    dst.variable(),
                                    method.variable(),
                                    index.into(),
                                ),
                                MethodKind::Set => self.bytecode.emit_set_property_setter_by_name(
                                    dst.variable(),
                                    method.variable(),
                                    index.into(),
                                ),
                                MethodKind::Ordinary => {
                                    self.bytecode.emit_define_own_property_by_name(
                                        dst.variable(),
                                        method.variable(),
                                        index.into(),
                                    );
                                }
                            }
                            self.register_allocator.dealloc(method);
                        }
                        PropertyName::Computed(name_node) => {
                            self.compile_object_literal_computed_method(
                                name_node,
                                (&**m).into(),
                                kind,
                                dst,
                            );
                        }
                    }
                }
                PropertyDefinition::SpreadObject(expr) => {
                    let source = self.register_allocator.alloc();
                    self.compile_expr(expr, &source);
                    self.bytecode.emit_copy_data_properties(
                        dst.variable(),
                        source.variable(),
                        ThinVec::new(),
                    );
                    self.register_allocator.dealloc(source);
                }
                PropertyDefinition::CoverInitializedName(_, _) => {
                    unreachable!("invalid assignment pattern in object literal")
                }
            }
        }
    }

    /// The names of the properties with which the literal starts, up to the first that is not a plain one: a value, a
    /// name alone or a method, whose name is no index and did not come before.
    fn first_names(&self, literal: &ObjectLiteral) -> Vec<JsString> {
        // A text for `JSON.parse` runs once.
        if self.json_parse {
            return Vec::new();
        }
        let mut names = Vec::new();
        let mut seen = FxHashSet::default();
        for property in literal.properties().iter().take(LiteralKeys::MAX) {
            let sym = match property {
                PropertyDefinition::IdentifierReference(ident) => ident.sym(),
                PropertyDefinition::Property(PropertyName::Literal(name), _)
                    if *name != Sym::__PROTO__ =>
                {
                    name.sym()
                }
                PropertyDefinition::MethodDefinition(method)
                    if !matches!(
                        method.kind(),
                        MethodDefinitionKind::Get | MethodDefinitionKind::Set
                    ) =>
                {
                    match method.name() {
                        PropertyName::Literal(name) => name.sym(),
                        PropertyName::Computed(_) => break,
                    }
                }
                _ => break,
            };
            let name = sym.to_js_string(self.interner());
            if !seen.insert(sym) || PropertyKey::index_of_text(&name).is_some() {
                break;
            }
            names.push(name);
        }
        names
    }

    /// The value of a property that `first_names` has taken, in a register of its own.
    fn compile_plain_property(
        &mut self,
        property: &PropertyDefinition,
        object: &Register,
    ) -> Register {
        match property {
            PropertyDefinition::IdentifierReference(ident) => {
                let value = self.register_allocator.alloc();
                self.access_get(Access::Variable { name: *ident }, &value);
                value
            }
            PropertyDefinition::Property(_, expr) => {
                let value = self.register_allocator.alloc();
                self.compile_expr(expr, &value);
                value
            }
            PropertyDefinition::MethodDefinition(method) => {
                let method = self.object_method((&**method).into(), MethodKind::Ordinary);
                self.bytecode
                    .emit_set_home_object(method.variable(), object.variable());
                method
            }
            _ => unreachable!("`first_names` takes only these"),
        }
    }

    fn compile_object_literal_computed_method(
        &mut self,
        expr: &Expression,
        function: FunctionSpec<'_>,
        kind: MethodKind,
        object: &Register,
    ) {
        let key = self.register_allocator.alloc();
        self.compile_expr(expr, &key);

        self.bytecode
            .emit_to_property_key(key.variable(), key.variable());

        let method = self.object_method(function, kind);
        let value: u32 = match kind {
            MethodKind::Get => 1,
            MethodKind::Set => 2,
            MethodKind::Ordinary => 0,
        };

        self.bytecode
            .emit_set_function_name(method.variable(), key.variable(), value.into());
        self.bytecode
            .emit_set_home_object(method.variable(), object.variable());

        match kind {
            MethodKind::Get => self.bytecode.emit_set_property_getter_by_value(
                method.variable(),
                key.variable(),
                object.variable(),
            ),
            MethodKind::Set => self.bytecode.emit_set_property_setter_by_value(
                method.variable(),
                key.variable(),
                object.variable(),
            ),
            MethodKind::Ordinary => self.bytecode.emit_define_own_property_by_value(
                method.variable(),
                key.variable(),
                object.variable(),
            ),
        }

        self.register_allocator.dealloc(key);
        self.register_allocator.dealloc(method);
    }
}
