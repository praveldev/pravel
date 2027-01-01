//! pravel: a NestJS-style framework core for Rust, running on Axum.
//!
//! This crate gathers the others. Most applications only need [`prelude`].
//!
//! The `macros` feature, on by default, adds the attribute macros. Everything also works without them.
//! The `microservices` feature, off by default, adds message handlers, clients and the TCP transport.
//! The `global` feature, off by default, is for applications with `#[global]` modules.

// The exports are listed by name, so that an item added to a member crate does not become public here without
// a decision.

pub use pravel_common::{
    ArgumentMetadata, ArgumentsHost, ArrayItems, BODY_LIMIT, BadGatewayException,
    BadRequestException, BeforeApplicationShutdown, Body, BoxFuture, Bytes, CallHandler,
    CanActivate, Catch, ClassInfo, ConflictException, ContextType, ContextTypeError,
    DefaultValuePipe, DeserializePipe, Exception, ExceptionBody, ExceptionFilter, ExecutionContext,
    Extensions, ForbiddenException, GatewayTimeoutException, GoneException, HandlerInfo, Handshake,
    HeaderMap, HeaderName, HeaderValue, HttpArgumentsHost, HttpException, HttpRequest,
    HttpResponse, HttpVersionNotSupportedException, ImATeapotException, Interceptor,
    InternalServerErrorException, IntoReply, MessageEvent, Metadata, MetadataKey, Method,
    MethodNotAllowedException, Middleware, MisdirectedException, NAMESPACE, Next, NextHandler,
    NotAcceptableException, NotFoundException, NotImplementedException, OnApplicationBootstrap,
    OnApplicationShutdown, OnModuleDestroy, OnModuleInit, Outcome, ParamType, ParseArrayPipe,
    ParseBoolPipe, ParseIntPipe, PayloadTooLargeException, PipeTransform,
    PreconditionFailedException, Reply, RequestTimeoutException, Result, RpcArgumentsHost,
    RpcException, RpcMessage, ServiceUnavailableException, ShutdownSignal, StatusCode,
    StreamableFile, UnauthorizedException, UnprocessableEntityException,
    UnsupportedMediaTypeException, Uri, Validate, ValidationPipe, Value, default_exception_reply,
};
/// The crates behind the data of an application: serialization and JSON. The versions are those of pravel.
pub use pravel_common::{serde, serde_json};
/// Writes a JSON value: `json!({ "id": 1 })`. Also in the prelude, beside [`Value`].
pub use serde_json::json;
// `Factory` is defined below: it creates applications on Axum, which the one of `pravel_core` does not know.
pub use pravel_core::{
    App, AppError, ApplicationContext, Arg, Chain, CompiledHandler, CompiledRoute, ConnectedServer,
    ContextArg, Controller, ControllerBuilder, CustomArg, Decorators, DependencyList, DescribedBy,
    Discoverable, Discovered, Export, Global, GlobalEnhancers, GuardRejection, Handler,
    HandlerRegistry, HandlerTypes, HttpAdapter, HttpRoutes, HttpTrigger, HttpsOptions, Identity,
    Import, ImportGlobal, Injectable, Injected, ListenAddress, MetadataTarget, MiddlewareBinding,
    Module, ModuleBuilder, ModuleImports, ModuleOptions, NoHttp, NotFoundHandler, OptionsModule,
    Own, ParamInfo, ParamSource, ParamSources, Pipeline, ProviderCell, Reflector, RequestProvider,
    RequestScoped, RequestScopedArg, Resolve, ResolveAll, ResolveFrom, Route, RouteBuilder,
    RouteDescription, RouteInfo, RoutePipes, RouteTree, RouteTrigger, RouterModule, Routes,
    RunningServer, ServeOptions, ShutdownHandle, TransportTrigger, TypeDescription, TypeRef, Typed,
    TypedArg, VERSION_NEUTRAL, Version, VersioningOptions, ViaGlobal, body, body_field, context,
    custom, custom_typed, dependency_depth, global, header, inject, module_depth, param, payload,
    payload_field, query, query_all, request_scoped,
};
// Starts the program without the macro. Not in the prelude, where a glob import called `run` would be a surprise.
pub use pravel_core::run;
// Generated code names these.
#[doc(hidden)]
pub use pravel_core::{__private, ModuleDepth, ModuleLoader};
#[cfg(feature = "macros")]
pub use pravel_macros::{
    controller, global, injectable, interface, main, module, set_metadata, use_filters, use_guards,
    use_interceptors, use_pipes,
};
#[cfg(feature = "microservices")]
pub use pravel_microservices::{
    ClientError, ClientProxy, ClientTransport, ConnectMicroservice, EventOutcome, HandlerKind,
    MessageRouter, Microservice, MicroserviceOptions, PacketError, Pattern, RequestKind,
    RequestPacket, ResponsePacket, RpcContextArg, TcpClient, TcpContext, TcpServer, Transport,
    create_microservice, event_pattern, message_pattern, rpc_context,
};
pub use pravel_platform_axum::{AxumAdapter, axum};

/// What an application normally needs: `use pravel::prelude::*;`. Everything else is imported from [`pravel`](crate).
///
/// It includes [`Arc`](std::sync::Arc), because every shared provider is taken as one. Your own
/// type of the same name, or one you import by name, takes precedence over anything here.
pub mod prelude {
    // Application.
    pub use crate::{App, AppError, ApplicationContext, AxumAdapter, Factory};
    // Modules.
    pub use crate::{
        Export, Injectable, Module, ModuleBuilder, ModuleOptions, OptionsModule, module_depth,
    };
    // Attribute macros. `global` comes from their crate, because `crate::global` is a function too.
    #[cfg(feature = "macros")]
    pub use crate::{
        controller, injectable, interface, module, set_metadata, use_filters, use_guards,
        use_interceptors, use_pipes,
    };
    #[cfg(feature = "macros")]
    pub use pravel_macros::global;
    // Routes.
    pub use crate::{
        Controller, ControllerBuilder, Decorators, ParamSource, RouteBuilder, RouteInfo,
        RoutePipes, RouteTree, RouterModule, Routes, body, body_field, context, custom,
        custom_typed, header, param, query, query_all, request_scoped,
    };
    // Request scope.
    pub use crate::{RequestProvider, RequestScoped};
    // Middleware and versioning.
    pub use crate::{Middleware, Next, VERSION_NEUTRAL, Version, VersioningOptions};
    // Enhancers.
    pub use crate::{
        ArgumentMetadata, CallHandler, CanActivate, DefaultValuePipe, DeserializePipe,
        ExceptionFilter, Interceptor, ParseArrayPipe, ParseBoolPipe, ParseIntPipe, PipeTransform,
        Validate, ValidationPipe,
    };
    // Context.
    pub use crate::{
        ArgumentsHost, ContextType, ExecutionContext, MetadataKey, MetadataTarget, Reflector,
    };
    // Results.
    pub use crate::{
        BadGatewayException, BadRequestException, ConflictException, Exception, ExceptionBody,
        ForbiddenException, GatewayTimeoutException, GoneException, HttpException,
        HttpVersionNotSupportedException, ImATeapotException, InternalServerErrorException,
        MessageEvent, MethodNotAllowedException, MisdirectedException, NotAcceptableException,
        NotFoundException, NotImplementedException, PayloadTooLargeException,
        PreconditionFailedException, Reply, RequestTimeoutException, Result,
        ServiceUnavailableException, StreamableFile, UnauthorizedException,
        UnprocessableEntityException, UnsupportedMediaTypeException,
    };
    // Lifecycle.
    pub use crate::{
        BeforeApplicationShutdown, OnApplicationBootstrap, OnApplicationShutdown, OnModuleDestroy,
        OnModuleInit, ShutdownSignal,
    };
    // Microservices.
    #[cfg(feature = "microservices")]
    pub use crate::{
        ClientError, ClientProxy, ConnectMicroservice, Microservice, MicroserviceOptions,
        RpcException, TcpClient, TcpContext, TcpServer, event_pattern, message_pattern, payload,
        payload_field, rpc_context,
    };
    // Types from elsewhere.
    pub use crate::{HeaderName, HeaderValue, StatusCode, Value, json};
    pub use std::sync::Arc;
}

/// Creates applications (`NestFactory`), on Axum by default.
pub struct Factory;

impl Factory {
    /// Creates an application on Axum (`NestFactory.create`). Fails when a module fails to build, or with
    /// `AppError::NotStartedByMain` outside [`run`] and `#[pravel::main]`.
    pub async fn create<M: Module>() -> Result<App<M, AxumAdapter>, AppError> {
        Self::create_with_adapter(AxumAdapter::new()).await
    }

    /// Same as [`pravel_core::Factory::create_with_adapter`].
    pub async fn create_with_adapter<M: Module, A: HttpAdapter>(
        adapter: A,
    ) -> Result<App<M, A>, AppError> {
        pravel_core::Factory::create_with_adapter(adapter).await
    }

    /// Same as [`pravel_core::Factory::create_application_context`]
    /// (`NestFactory.createApplicationContext`).
    pub async fn create_application_context<M: Module>() -> Result<ApplicationContext<M>, AppError>
    {
        pravel_core::Factory::create_application_context().await
    }

    /// Creates every module and an application that serves messages of `transport`
    /// (`NestFactory.createMicroservice`). Runs no lifecycle hook. Fails when a module fails to build, or with
    /// `AppError::NotStartedByMain` outside [`run`] and `#[pravel::main]`.
    #[cfg(feature = "microservices")]
    pub async fn create_microservice<M: Module>(
        transport: impl Transport,
    ) -> Result<Microservice<M>, AppError> {
        pravel_microservices::create_microservice(transport).await
    }
}

/// Compiles the Rust blocks of the README as doctests.
#[cfg(all(doctest, feature = "macros"))]
#[doc = include_str!("../../../README.md")]
pub struct ReadmeDoctests;
