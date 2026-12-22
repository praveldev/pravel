//! What the types of a handler say about it, kept for a crate that documents routes.

use std::{
    any::{Any, TypeId},
    marker::PhantomData,
    sync::Arc,
};

use pravel_common::{ArgumentMetadata, ClassInfo, HandlerInfo, StatusCode};

use crate::Version;

/// The identity and the name of a type, kept for a crate that describes routes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypeRef {
    id: TypeId,
    name: &'static str,
}

impl TypeRef {
    /// Returns the reference of `T`.
    pub fn of<T: 'static>() -> Self {
        Self {
            id: TypeId::of::<T>(),
            name: std::any::type_name::<T>(),
        }
    }

    /// Returns the identity.
    pub fn id(&self) -> TypeId {
        self.id
    }

    /// Returns the full name, as `std::any::type_name` writes it. For messages only.
    pub fn name(&self) -> &'static str {
        self.name
    }
}

/// A type inside a type of the core, so that another crate can implement [`DescribedBy`] for it.
pub struct Typed<T>(PhantomData<fn() -> T>);

/// Implemented for `Typed<T>` by a crate that can describe `T`; `D` is a type of that crate. An application can have
/// one such crate: `#[controller]` lets the compiler find `D`.
pub trait DescribedBy<D> {
    /// Writes the description of the type into `target`, a value of the describing crate. Does nothing for a value
    /// of another type.
    fn describe(target: &mut dyn Any);
}

/// How one type is described.
#[derive(Clone, Copy)]
pub struct TypeDescription {
    ty: TypeRef,
    describe: fn(&mut dyn Any),
}

impl TypeDescription {
    /// Pairs `T` with the function that describes it.
    pub fn new<T: 'static>(describe: fn(&mut dyn Any)) -> Self {
        Self {
            ty: TypeRef::of::<T>(),
            describe,
        }
    }

    /// Returns the type.
    pub fn ty(&self) -> TypeRef {
        self.ty
    }

    /// Writes the description into `target`.
    pub fn describe(&self, target: &mut dyn Any) {
        (self.describe)(target);
    }
}

/// One argument of a handler, as its source describes it.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct ParamInfo {
    /// Where the value is read, and under which name.
    pub metadata: ArgumentMetadata,
    /// The type the handler receives.
    pub ty: TypeRef,
    /// Whether a pipe supplies a value when the request has none.
    pub has_default: bool,
}

impl ParamInfo {
    /// Describes an argument without a default, for a hand-written `ParamSource`.
    pub fn new(metadata: ArgumentMetadata, ty: TypeRef) -> Self {
        Self {
            metadata,
            ty,
            has_default: false,
        }
    }
}

/// What the types of a handler say about it. Built once, at startup.
#[non_exhaustive]
pub struct HandlerTypes {
    /// The arguments read from the request.
    pub params: Vec<ParamInfo>,
    /// The type inside the `Ok` of the handler.
    pub returns: TypeRef,
    /// The descriptions given to `RouteBuilder::types`.
    pub known: Vec<TypeDescription>,
    /// The text given to `RouteBuilder::comment`.
    pub comment: Option<&'static str>,
}

/// One handler of a [`CompiledRoute`](crate::CompiledRoute).
#[non_exhaustive]
#[derive(Clone)]
pub struct RouteDescription {
    /// Name and metadata of the handler.
    pub handler: Arc<HandlerInfo>,
    /// Name and metadata of the controller.
    pub class: Arc<ClassInfo>,
    /// The version in effect, `None` when versioning is off or none is declared.
    pub version: Option<Version>,
    /// Status of a reply that sets none.
    pub status: StatusCode,
    /// The types of the handler.
    pub types: Arc<HandlerTypes>,
}
