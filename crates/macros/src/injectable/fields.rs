//! The injected fields of a class.

use quote::quote;
use syn::{Field, Fields, ItemStruct, Type};

use super::{Creation, InjectedFields, MAX_DEPENDENCIES};
use crate::support::{
    Errors, carried_attributes, display, is_phantom_data, reject_cfg, type_name, ungrouped,
};

/// Reads how a class is created from its fields, and reports what is wrong with them. `item` is what the user wrote
/// them in.
pub fn read_fields(class: &ItemStruct, item: &str, errors: &mut Errors) -> Creation {
    match check_fields(&class.fields, item, errors) {
        Some(dependencies) => {
            let attributes = class.fields.iter().flat_map(|field| &field.attrs);
            let attributes: Vec<_> = attributes.cloned().collect();
            let names = class.fields.iter().map(|field| field.ident.clone());
            Creation::Fields(InjectedFields {
                dependencies,
                names: names.collect(),
                markers: class.fields.iter().map(is_marker).collect(),
                carried: carried_attributes(&attributes),
                span: class.ident.span(),
            })
        }
        None => Creation::Invalid,
    }
}

/// Tells whether a field only holds a type parameter.
fn is_marker(field: &Field) -> bool {
    is_phantom_data(&field.ty)
}

/// Returns the types of the injected fields, or `None` after reporting what is wrong with them.
fn check_fields(fields: &Fields, item: &str, errors: &mut Errors) -> Option<Vec<Type>> {
    let mut is_valid = true;
    for field in fields {
        is_valid &= reject_cfg(&field.attrs, "an injected field", item, errors);
        if let Type::Reference(reference) = ungrouped(&field.ty) {
            let owned = suggest_owned(&reference.elem);
            let message = format!("injected fields are owned: write {owned}");
            errors.push(&field.ty, message);
            is_valid = false;
        }
    }
    let injected = || fields.iter().filter(|field| !is_marker(field));
    if let Some(field) = injected().nth(MAX_DEPENDENCIES) {
        let (name, ty) = (&field.ident, &field.ty);
        errors.push(
            quote!(#name #ty),
            "a class takes at most 16 dependencies. Group some of them in another provider",
        );
        is_valid = false;
    }
    is_valid.then(|| injected().map(|field| field.ty.clone()).collect())
}

/// Returns what to write instead of a reference to `ty`, for an error message. Only this advice depends on the name of
/// the type: a user may have a provider called `Reflector`.
pub fn suggest_owned(ty: &Type) -> String {
    let shown = display(ty);
    match type_name(ty) {
        Some(name) if name == "Arc" => format!("`{shown}`"),
        Some(name) if name == "Reflector" => format!(
            "`{shown}` by value for pravel's own, or `Arc<{shown}>` for a provider of yours with that name"
        ),
        _ => format!("`Arc<{shown}>`"),
    }
}
