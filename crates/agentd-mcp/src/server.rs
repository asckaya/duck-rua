use crate::catalog;
use crate::tools::{Output, Tools};
use crate::vision::encode;
use rmcp::handler::server::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, InitializeResult,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::stdio;
use rmcp::{ErrorData, RoleServer, ServiceExt};
use serde_json::Value;
use std::sync::Arc;
use tracing::Instrument;
const INSTRUCTIONS: &str = "\
You drive a small four-legged robot duck with a head camera and scripted skills named by `observe`. \
Every action is bounded and reports why it failed; read the result before retrying, and use `observe` \
when an action is refused (fallen, pad taken, low battery, daemon starting). Motions are jobs: \
`goto`, `step`, `drive` and `scan` return a job id, `wait` collects the result, `cancel` ends one \
job and `stop` ends everything. Prefer `goto` to `drive` when there is a destination, and wait \
before chaining motions.";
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
    tools_for(&catalog::names(), false)
}
fn tools_for(names: &[&'static str], brief: bool) -> Vec<Tool> {
    catalog::CATALOG
        .iter()
        .filter(|tool| names.contains(&tool.name))
        .map(|tool| {
            let Value::Object(schema) = (tool.schema)() else { unreachable!("a schema is an object") };
            let description = if brief {
                tool.description.split_once(". ").map_or(tool.description, |(first, _)| first)
            } else {
                tool.description
            };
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
        Ok(ListToolsResult::with_all_items(tools_for(&self.enabled, self.brief)))
    }
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name: &str = request.name.as_ref();
        let started = std::time::Instant::now();
        if !self.enabled.contains(&name) {
            tracing::warn!(tool = %name, "mcp tool is not enabled");
            return Err(ErrorData::invalid_params(format!("tool `{name}` is not enabled on this server"), None));
        }
        let args = request.arguments.map(Value::Object).unwrap_or(Value::Null);
        let output =
            self.tools.call(&request.name, args).instrument(tracing::info_span!("mcp.call_tool", tool = %name)).await;
        tracing::info!(tool = %name, failed = output.failed, job = ?output.job, elapsed_ms = started.elapsed().as_millis() as u64, "mcp tool call");
        Ok(result(output).into())
    }
}
fn result(output: Output) -> CallToolResult {
    let mut content = Vec::with_capacity(1 + output.images.len());
    content.push(ContentBlock::text(output.text));
    for image in &output.images {
        content.push(ContentBlock::image(encode(image), image.mime));
    }
    let structured = serde_json::json!({ "code": output.code, "failed": output.failed, "job": output.job, });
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
        let full: usize = tools_for(&catalog::names(), false).iter().map(length).sum();
        let brief: usize = tools_for(&catalog::names(), true).iter().map(length).sum();
        assert!(brief < full / 2, "brief {brief} vs full {full}");
        assert!(tools_for(&catalog::names(), true).iter().all(|tool| length(tool) > 0));
    }
}
