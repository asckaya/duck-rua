use std::sync::Arc;

use rmcp::handler::server::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, InitializeResult,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::stdio;
use rmcp::{ErrorData, RoleServer, ServiceExt};
use serde_json::Value;

use agentd_core::duck::Speaks;

use crate::catalog;
use crate::tools::{Output, Tools};
use crate::vision::encode;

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
    enabled: Arc<Vec<&'static str>>,
    brief: bool,
}

impl AgentdServer {
    pub fn new(tools: Arc<Tools>) -> Self {
        Self { tools, enabled: Arc::new(catalog::names()), brief: false }
    }

    pub fn with_tools(self, enabled: Vec<&'static str>) -> Self {
        Self { enabled: Arc::new(enabled), ..self }
    }

    pub fn with_brief(self, brief: bool) -> Self {
        Self { brief, ..self }
    }

    pub async fn serve_stdio(self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let service = self.serve(stdio()).await?;
        service.waiting().await?;
        Ok(())
    }
}

#[cfg(feature = "http")]
pub fn streamable_http(tools: Arc<Tools>, hosts: &[String]) -> axum::Router {
    streamable_http_with(tools, hosts, catalog::names(), false)
}

#[cfg(feature = "http")]
pub fn streamable_http_with(
    tools: Arc<Tools>,
    hosts: &[String],
    enabled: Vec<&'static str>,
    brief: bool,
) -> axum::Router {
    use axum::response::IntoResponse;
    use rmcp::transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    };

    let mut config = StreamableHttpServerConfig::default();
    config.json_response = true;
    // rmcp's own list is exact-string matching, so it cannot say "any address" — a duck reached
    // by its own IP would be refused. The guard below is the one this deployment already means:
    // an address is itself, and a name must be one the settings list.
    config = config.disable_allowed_hosts();
    let enabled = Arc::new(enabled);

    let service = StreamableHttpService::new(
        move || Ok(AgentdServer::new(Arc::clone(&tools)).with_tools((*enabled).clone()).with_brief(brief)),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    let allowed = Arc::new(crate::allowed_hosts(hosts));
    axum::Router::new().route("/mcp", axum::routing::any_service(service)).layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let allowed = Arc::clone(&allowed);
            async move {
                let host = request.headers().get(axum::http::header::HOST).and_then(|value| value.to_str().ok());
                if crate::host_is_allowed(host, &allowed) {
                    next.run(request).await
                } else {
                    (axum::http::StatusCode::FORBIDDEN, "the Host header names a host this deployment does not serve")
                        .into_response()
                }
            }
        },
    ))
}

#[cfg(feature = "http")]
pub async fn serve_http(tools: Arc<Tools>, hosts: &[String], addr: std::net::SocketAddr) -> std::io::Result<()> {
    serve_http_with(tools, hosts, addr, catalog::names(), false).await
}

#[cfg(feature = "http")]
pub async fn serve_http_with(
    tools: Arc<Tools>,
    hosts: &[String],
    addr: std::net::SocketAddr,
    enabled: Vec<&'static str>,
    brief: bool,
) -> std::io::Result<()> {
    let app = streamable_http_with(tools, hosts, enabled, brief);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let bound = listener.local_addr()?;
    println!("tools: http://{bound}/mcp");
    axum::serve(listener, app).await
}

pub fn tools() -> Vec<Tool> {
    tools_for(&catalog::names(), false, Speaks::default())
}

fn tools_for(names: &[&'static str], brief: bool, speaks: Speaks) -> Vec<Tool> {
    catalog::CATALOG
        .iter()
        .filter(|tool| names.contains(&tool.name))
        .map(|tool| {
            let mut schema = match (tool.schema)() {
                Value::Object(map) => Value::Object(map),
                _ => Value::Object(serde_json::Map::new()),
            };
            if tool.name == "act" && !speaks.do_command {
                catalog::drop_member(&mut schema, "command");
            }
            let description = if brief {
                tool.description.split_once(". ").map_or(tool.description, |(first, _)| first)
            } else {
                tool.description
            };
            let Value::Object(schema) = schema else { unreachable!("a schema is an object") };
            Tool::new(tool.name, description, schema)
        })
        .collect()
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
        Ok(ListToolsResult::with_all_items(tools_for(&self.enabled, self.brief, self.tools.speaks())))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name: &str = request.name.as_ref();
        if !self.enabled.contains(&name) {
            return Err(ErrorData::invalid_params(format!("tool `{name}` is not enabled on this server"), None));
        }
        let args = request.arguments.map(Value::Object).unwrap_or(Value::Null);
        let output = self.tools.call(&request.name, args).await;
        Ok(result(output).into())
    }
}

fn result(output: Output) -> CallToolResult {
    let mut content = Vec::with_capacity(1 + output.images.len());
    content.push(ContentBlock::text(output.text));
    for image in &output.images {
        content.push(ContentBlock::image(encode(image), image.mime));
    }
    let structured = serde_json::json!({
        "code": output.code,
        "failed": output.failed,
        "job": output.job,
    });
    let mut result = if output.failed { CallToolResult::error(content) } else { CallToolResult::success(content) };
    result.structured_content = Some(structured);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_brief_description_is_shorter_but_still_a_sentence() {
        let length = |tool: &Tool| tool.description.as_deref().map_or(0, str::len);
        let full: usize = tools_for(&catalog::names(), false, Speaks::default()).iter().map(length).sum();
        let brief: usize = tools_for(&catalog::names(), true, Speaks::default()).iter().map(length).sum();
        assert!(brief < full / 2, "brief {brief} vs full {full}");
        assert!(tools_for(&catalog::names(), true, Speaks::default()).iter().all(|tool| length(tool) > 0));
    }

    /// The MCP face and the openai one must agree about a member the daemon refuses: both
    /// drop it from `act`, and it comes back when the daemon takes it.
    #[test]
    fn a_member_the_daemon_refuses_leaves_the_mcp_schema() {
        let act = |speaks: Speaks| {
            tools_for(&["act"], false, speaks).into_iter().find(|tool| tool.name == "act").expect("act")
        };
        let old = act(Speaks { api: 65, do_command: false, ..Speaks::default() });
        let current = act(Speaks::default());
        let property = |tool: &Tool| {
            tool.input_schema.get("properties").and_then(|properties| properties.get("command")).is_some()
        };
        assert!(!property(&old), "{:?}", old.input_schema.keys().collect::<Vec<_>>());
        assert!(property(&current));
    }
}
