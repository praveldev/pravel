//! The explicit exports of the umbrella crate (A3 of `docs/design/1.0-readiness.md`).
//!
//! Each name is imported once, so removing or renaming one breaks the build of this file.

#![allow(unused_imports)]

use pravel::{
    __private, App, AppError, ApplicationContext, Arg, ArgumentMetadata, ArgumentsHost, ArrayItems,
    AxumAdapter, BODY_LIMIT, BadGatewayException, BadRequestException, BeforeApplicationShutdown,
    Body, BoxFuture, Bytes, CallHandler, CanActivate, Catch, Chain, ClassInfo, ClientError,
    ClientProxy, ClientTransport, CompiledHandler, CompiledRoute, ConflictException,
    ConnectMicroservice, ConnectedServer, ContextArg, ContextType, ContextTypeError, Controller,
    ControllerBuilder, CustomArg, Decorators, DefaultValuePipe, DependencyList, DeserializePipe,
    Discoverable, Discovered, EventOutcome, Exception, ExceptionBody, ExceptionFilter,
    ExecutionContext, Export, Extensions, Factory, ForbiddenException, GatewayTimeoutException,
    GlobalEnhancers, GoneException, GuardRejection, Handler, HandlerInfo, HandlerKind,
    HandlerRegistry, HeaderMap, HeaderName, HeaderValue, HttpAdapter, HttpArgumentsHost,
    HttpException, HttpRequest, HttpResponse, HttpRoutes, HttpTrigger,
    HttpVersionNotSupportedException, HttpsOptions, Identity, ImATeapotException, Import,
    Injectable, Injected, Interceptor, InternalServerErrorException, IntoReply, ListenAddress,
    MessageEvent, MessageRouter, Metadata, MetadataKey, MetadataTarget, Method,
    MethodNotAllowedException, Microservice, MicroserviceOptions, Middleware, MiddlewareBinding,
    MisdirectedException, Module, ModuleBuilder, ModuleDepth, ModuleImports, ModuleLoader,
    ModuleOptions, Next, NextHandler, NoHttp, NotAcceptableException, NotFoundException,
    NotFoundHandler, NotImplementedException, OnApplicationBootstrap, OnApplicationShutdown,
    OnModuleDestroy, OnModuleInit, OptionsModule, Outcome, Own, PacketError, ParamSource,
    ParamSources, ParamType, ParseArrayPipe, ParseBoolPipe, ParseIntPipe, Pattern,
    PayloadTooLargeException, PipeTransform, Pipeline, PreconditionFailedException, ProviderCell,
    Reflector, Reply, RequestKind, RequestPacket, RequestProvider, RequestScoped, RequestScopedArg,
    RequestTimeoutException, Resolve, ResolveAll, ResolveFrom, ResponsePacket, Result, Route,
    RouteBuilder, RouteInfo, RoutePipes, RouteTree, RouteTrigger, RouterModule, Routes,
    RpcArgumentsHost, RpcContextArg, RpcException, RpcMessage, RunningServer, ServeOptions,
    ServiceUnavailableException, ShutdownHandle, ShutdownSignal, StatusCode, StreamableFile,
    TcpClient, TcpContext, TcpServer, Transport, TransportTrigger, TypedArg, UnauthorizedException,
    UnprocessableEntityException, UnsupportedMediaTypeException, Uri, VERSION_NEUTRAL, Validate,
    ValidationPipe, Value, Version, VersioningOptions, axum, body, body_field, context, controller,
    create_microservice, custom, custom_typed, default_exception_reply, dependency_depth,
    event_pattern, header, inject, injectable, message_pattern, module, module_depth, param,
    payload, payload_field, query, query_all, request_scoped, rpc_context, set_metadata,
    use_filters, use_guards, use_interceptors, use_pipes,
};

/// Keeps the file compiled: the imports above are the test.
#[test]
fn every_listed_name_is_exported() {}
