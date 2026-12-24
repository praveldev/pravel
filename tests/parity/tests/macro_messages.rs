//! Equality of the macro form of message handlers with the hand-written one: scenario Q2-a.
//!
//! The controller of section 4 of the 0.3 design is written twice, once with builder calls and once with
//! attributes. The same script of raw requests runs against both. The bytes written to the socket, the events of
//! guards, interceptors, pipes, filters and handlers, and the metadata the guards read must be the same.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use pravel::{Controller, ExceptionBody, prelude::*};
use pravel_parity::*;
use serde_json::{Value as Json, json};

/// Metadata of a handler.
static ROLE: MetadataKey<&str> = MetadataKey::new("role");

/// Guard that records the metadata of the handler and the names of the handler and the class.
#[injectable]
pub struct RoleGuard {
    reflector: Reflector,
}

impl CanActivate for RoleGuard {
    /// Records `roles <role> <handler> <class> <type>` and allows the call.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let role = self.reflector.get(&ROLE, ctx.get_handler()).copied();
        record(format!(
            "roles {role:?} {} {} {:?}",
            ctx.get_handler().name(),
            ctx.get_class().name(),
            ctx.get_type()
        ));
        Ok(true)
    }
}

/// Guard that rejects every call.
#[injectable]
pub struct Deny;

impl CanActivate for Deny {
    /// Records `deny` and rejects the call.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        record("deny");
        Ok(false)
    }
}

/// The controller, module and providers written with builder calls only.
mod by_hand {
    use super::*;

    /// Serves the math messages.
    pub struct MathController;

    impl MathController {
        /// Adds numbers.
        async fn sum(self: Arc<Self>, numbers: Vec<i64>) -> Result<i64> {
            record("handler sum");
            Ok(numbers.iter().sum())
        }

        /// Records a new user.
        async fn user_created(self: Arc<Self>, id: i64, context: TcpContext) -> Result<()> {
            record(format!(
                "handler user_created {id} {}",
                context.get_pattern()
            ));
            Ok(())
        }

        /// Answers the guard's refusal in vain.
        async fn forbidden(self: Arc<Self>) -> Result<()> {
            record("handler forbidden");
            Ok(())
        }

        /// Fails with an error for the caller.
        async fn fails(self: Arc<Self>) -> Result<()> {
            Err(RpcException::new(ExceptionBody::Json(json!({ "code": 7 }))).into())
        }

        /// Fails with an exception that its filter answers.
        async fn filtered(self: Arc<Self>) -> Result<()> {
            Err(BadRequestException::new("no").into())
        }

        /// Answers HTTP, which a microservice ignores.
        async fn health(self: Arc<Self>) -> Result<&'static str> {
            Ok("ok")
        }
    }

    impl Controller for MathController {
        type Injectables = (Arc<RoleGuard>, Arc<Deny>);

        /// Describes the handlers.
        fn routes((roles, deny): Self::Injectables) -> ControllerBuilder<Self> {
            ControllerBuilder::new("math")
                .use_guards(Step::<'C', 1>)
                .use_interceptors(Step::<'C', 1>)
                .use_pipes(Step::<'C', 1>)
                .route(
                    message_pattern(json!({ "cmd": "sum" }))
                        .use_guards(roles)
                        .set_metadata(&ROLE, "calc")
                        .use_interceptors(Step::<'M', 1>)
                        .use_pipes(Step::<'M', 1>)
                        .params((payload().to::<Vec<i64>>(),))
                        .handler(Self::sum),
                )
                .route(
                    event_pattern("user_created")
                        .params((
                            payload_field("id").pipe(ParseIntPipe),
                            rpc_context::<TcpContext>(),
                        ))
                        .handler(Self::user_created),
                )
                .route(
                    message_pattern("forbidden")
                        .use_guards(deny)
                        .handler(Self::forbidden),
                )
                .route(message_pattern("fails").handler(Self::fails))
                .route(
                    message_pattern("filtered")
                        .use_filters(Step::<'M', 1>)
                        .handler(Self::filtered),
                )
                .route(RouteBuilder::get("health").handler(Self::health))
        }
    }

    /// Owns the providers and the controller.
    pub struct Module {
        roles: Arc<RoleGuard>,
        deny: Arc<Deny>,
        controller: Arc<MathController>,
    }

    impl pravel::Module for Module {
        type Imports = ();

        /// Creates the guards and the controller.
        async fn create((): ()) -> Result<Self> {
            Ok(Self {
                roles: Arc::new(RoleGuard {
                    reflector: Reflector,
                }),
                deny: Arc::new(Deny),
                controller: Arc::new(MathController),
            })
        }

        /// Declares the controller.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module.controller(&self.controller, (self.roles.clone(), self.deny.clone()));
        }
    }
}

/// The same controller and module written with attributes.
mod with_macros {
    use super::*;

    /// Serves the math messages.
    #[injectable]
    pub struct MathController;

    #[controller("math")]
    #[use_guards(Step<'C', 1>)]
    #[use_interceptors(Step<'C', 1>)]
    #[use_pipes(Step<'C', 1>)]
    impl MathController {
        /// Adds numbers.
        #[message_pattern(json!({ "cmd": "sum" }))]
        #[use_guards(RoleGuard)]
        #[set_metadata(ROLE, "calc")]
        #[use_interceptors(Step<'M', 1>)]
        #[use_pipes(Step<'M', 1>)]
        async fn sum(&self, #[payload] numbers: Vec<i64>) -> Result<i64> {
            record("handler sum");
            Ok(numbers.iter().sum())
        }

        /// Records a new user.
        #[event_pattern("user_created")]
        async fn user_created(
            &self,
            #[payload("id", ParseIntPipe)] id: i64,
            #[ctx] context: TcpContext,
        ) -> Result<()> {
            record(format!(
                "handler user_created {id} {}",
                context.get_pattern()
            ));
            Ok(())
        }

        /// Answers the guard's refusal in vain.
        #[message_pattern("forbidden")]
        #[use_guards(Deny)]
        async fn forbidden(&self) -> Result<()> {
            record("handler forbidden");
            Ok(())
        }

        /// Fails with an error for the caller.
        #[message_pattern("fails")]
        async fn fails(&self) -> Result<()> {
            Err(RpcException::new(ExceptionBody::Json(json!({ "code": 7 }))).into())
        }

        /// Fails with an exception that its filter answers.
        #[message_pattern("filtered")]
        #[use_filters(Step<'M', 1>)]
        async fn filtered(&self) -> Result<()> {
            Err(BadRequestException::new("no").into())
        }

        /// Answers HTTP, which a microservice ignores.
        #[get("health")]
        async fn health(&self) -> Result<&'static str> {
            Ok("ok")
        }
    }

    /// Owns the providers and the controller.
    #[module(controllers = [MathController], providers = [RoleGuard, Deny])]
    pub struct Module;
}

/// What a script of requests produced.
#[derive(Debug, PartialEq)]
struct Outcome {
    /// The frames the service wrote, as they travelled.
    wire: Vec<String>,
    /// The events of the application, in order, after each step.
    events: Vec<Vec<String>>,
}

/// Runs the script of Q2-a against a microservice of the module `M`.
async fn run<M: pravel::Module>() -> Outcome {
    start_journal();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mut service = Factory::create_microservice::<M>(TcpServer::from_listener(listener))
        .await
        .unwrap();
    service
        .use_global_guards(Step::<'G', 1>)
        .use_global_interceptors(Step::<'G', 1>)
        .use_global_pipes(Step::<'G', 1>);
    let handle = service.shutdown_handle();
    let serving = tokio::spawn(service.listen());
    let mut raw = Raw::connect(address).await;
    let mut outcome = Outcome {
        wire: Vec::new(),
        events: Vec::new(),
    };
    let requests = [
        (json!({ "cmd": "sum" }), json!([1, 2, 3])),
        (json!({ "cmd": "sum" }), json!("not numbers")),
        (json!("forbidden"), Json::Null),
        (json!("fails"), Json::Null),
        (json!("filtered"), Json::Null),
        (json!("unknown"), Json::Null),
    ];
    for (pattern, data) in requests {
        raw.send(&request(pattern, data)).await;
        outcome.wire.push(raw.read_wire().await.wire());
        outcome.events.push(take_journal());
    }
    // An event has no answer, so the test waits until its handler has recorded itself.
    raw.send(&json!({ "pattern": "user_created", "data": { "id": "42" } }))
        .await;
    let mut events = Vec::new();
    within("the event handler", async {
        while !events
            .iter()
            .any(|event: &String| event.starts_with("handler user_created"))
        {
            events.extend(take_journal());
            tokio::task::yield_now().await;
        }
    })
    .await;
    outcome.events.push(events);
    handle.shutdown();
    within("listen returns", serving).await.unwrap().unwrap();
    outcome
}

/// Q2-a: the same answers on the wire, the same events and the same metadata, whichever way the controller is
/// written.
#[tokio::test]
async fn q2_a_macro_form_equals_hand_written_form() {
    let by_hand = run::<by_hand::Module>().await;
    let with_macros = run::<with_macros::Module>().await;
    assert_eq!(by_hand, with_macros);

    // And both are right: the answers, and the order of the enhancers around the handlers.
    let frames: Vec<Json> = by_hand
        .wire
        .iter()
        .map(|wire| serde_json::from_str(wire.split_once('#').unwrap().1).unwrap())
        .collect();
    let internal = json!({ "status": "error", "message": "Internal server error" });
    let no_handler = "There is no matching message handler defined in the remote service.";
    let expected = [
        response(json!(6)),
        failure(internal),
        failure(json!({ "status": "error", "message": "Forbidden resource" })),
        failure(json!({ "code": 7 })),
        response(json!("filter M1")),
        failure(json!(no_handler)),
    ];
    assert_eq!(frames, expected);
    let first = [
        "guard G1",
        "guard C1",
        "roles Some(\"calc\") sum MathController Rpc",
        "before G1",
        "before C1",
        "before M1",
        "pipe G1 Body()",
        "pipe C1 Body()",
        "pipe M1 Body()",
        "handler sum",
        "after M1",
        "after C1",
        "after G1",
    ];
    assert_eq!(by_hand.events[0], first);
    let user = [
        "guard G1",
        "guard C1",
        "before G1",
        "before C1",
        "pipe G1 Body(id)",
        "pipe C1 Body(id)",
        "handler user_created 42 user_created",
        "after C1",
        "after G1",
    ];
    assert_eq!(by_hand.events[6], user);
}
