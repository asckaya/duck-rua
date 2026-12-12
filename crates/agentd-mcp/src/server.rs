//! The MCP face: the same verbs, published over stdio.
//!
//! The table in [`crate::catalog`] is the only place a name or a description is written. This
//! Deriving either from `#[tool]` attributes on methods would make every tool exist three times —
//! a method, an attribute, and a line in the client's config — and the three can disagree
//! silently. Publishing the table keeps the MCP surface a view of one data structure, so the
//! model-facing descriptions cannot drift from the ones the built-in loop uses.

use std::sync::{Arc, OnceLock};

use rmcp::handler::server::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    InitializeResult, ListToolsResult, PaginatedRequestParams, ServerCapabilities, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::stdio;
use rmcp::{ErrorData, RoleServer, ServiceExt};
use serde_json::Value;

use crate::catalog;
use crate::tools::{Output, Tools};
use crate::vision::encode;

/// Read once by a model at `initialize`, so it has to say what the duck is and what the two
/// rules are that the tool descriptions assume.
const INSTRUCTIONS: &str = "\
You are driving a small four-legged robot duck. It walks, it has a head camera, and it has a \
set of scripted skills whose names you must read from `observe` rather than guess.

Three things are true of every action here: it ends by itself (a destination, a duration, or a \
refusal — nothing keeps moving after you stop asking); it reports why it failed, so read the \
sentence rather than retrying the same call; and it can be refused for reasons that have \
nothing to do with you — the robot is fallen, a person has taken the controller, the battery is \
low, or the daemon is still getting up. When an action is refused, `observe` tells you which.

Motions are jobs, not calls. `goto`, `step`, `drive` and `scan` answer in milliseconds with a \
job id and keep running while you talk; `wait` on that id (or with no id, for whichever job \
finishes next) returns the sentence with the numbers, including `executed` — whether the duck \
actually drove — and `stop`, which says how it ended. `cancel` ends one job; `stop` ends \
everything and does not need this process to be the one driving.

Prefer `goto` over `drive` whenever there is a destination, and `wait` for it before deciding \
what to do next rather than chaining motions blind.";

#[derive(Debug, Clone)]
pub struct AgentdServer {
    tools: Arc<Tools>,
}

impl AgentdServer {
    pub fn new(tools: Arc<Tools>) -> Self {
        Self { tools }
    }

    /// Answer MCP requests on stdin/stdout until the client goes away.
    pub async fn serve_stdio(self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let service = self.serve(stdio()).await?;
        service.waiting().await?;
        Ok(())
    }
}

/// The same tools over streamable HTTP, mounted at `/mcp`.
///
/// A child process on the same machine can speak stdio, but a phone, a second robot or a hosted
/// assistant cannot: they need a URL. Sessions are kept because a client that negotiates before
/// `2026-07-28` expects one, and `json_response` is on so a single-shot `tools/call` comes back
/// as plain JSON rather than an event stream — easier for `curl`, and the twenty-two tools never emit
/// progress notifications mid-call.
///
/// Host checking is rmcp's defence against DNS rebinding, and it only accepts loopback by
/// default. That is the right default for a robot: reaching it from the LAN is a decision the
/// owner makes with `[panel] hosts` in the settings, not something that happens because the bind
/// address happened to be `0.0.0.0`.
#[cfg(feature = "http")]
pub fn streamable_http(tools: Arc<Tools>, hosts: &[String]) -> axum::Router {
    use rmcp::transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    };

    let mut config = StreamableHttpServerConfig::default();
    config.json_response = true;
    config.allowed_hosts = crate::allowed_hosts(hosts);

    let service = StreamableHttpService::new(
        move || Ok(AgentdServer::new(Arc::clone(&tools))),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    axum::Router::new().route("/mcp", axum::routing::any_service(service))
}

/// Serve the tools over streamable HTTP and nothing else, for a duck whose panel is
/// somewhere else (or not built at all).
#[cfg(feature = "http")]
pub async fn serve_http(
    tools: Arc<Tools>,
    hosts: &[String],
    addr: std::net::SocketAddr,
) -> std::io::Result<()> {
    let app = streamable_http(tools, hosts);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    // The address we actually got: `:0` is a legitimate request.
    let bound = listener.local_addr()?;
    println!("tools: http://{bound}/mcp");
    axum::serve(listener, app).await
}

/// The published tool list, built from the catalog.
///
/// Built once: `list_tools` can arrive on every client handshake, and twenty-two schemas are a
/// constant. The clone below is a `Cow` bump per name plus the schema maps — 18 µs versus the
/// 61 µs it takes to generate them.
pub fn tools() -> Vec<Tool> {
    static TOOLS: OnceLock<Vec<Tool>> = OnceLock::new();
    TOOLS
        .get_or_init(|| {
            catalog::CATALOG
                .iter()
                .map(|tool| {
                    let schema = match (tool.schema)() {
                        Value::Object(map) => map,
                        _ => serde_json::Map::new(),
                    };
                    Tool::new(tool.name, tool.description, schema)
                })
                .collect()
        })
        .clone()
}

impl ServerHandler for AgentdServer {
    fn get_info(&self) -> InitializeResult {
        InitializeResult::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("agentd", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = request.arguments.map(Value::Object).unwrap_or(Value::Null);
        let output = self.tools.call(&request.name, args).await;
        Ok(result(output).into())
    }
}

/// A tool result is a prose answer plus, sometimes, a picture.
///
/// A tool that ran and did not succeed is `error`, not a protocol error: the model needs to
/// read the sentence, and a JSON-RPC fault carries no content to read.
fn result(output: Output) -> CallToolResult {
    let mut content = Vec::with_capacity(1 + output.images.len());
    content.push(ContentBlock::text(output.text));
    for image in &output.images {
        content.push(ContentBlock::image(encode(image), image.mime));
    }
    if output.failed {
        CallToolResult::error(content)
    } else {
        CallToolResult::success(content)
    }
}
