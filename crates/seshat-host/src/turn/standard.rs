//! The standard base tools of a turn: files (with the language servers' diagnostics after an edit), search, the repo
//! map, the shells and their background jobs, git, `diagnostics` and `web_fetch`.
//!
//! The same set the command line builds; the host owns one [`Jobs`] so a background command outlives the turn that
//! started it. Web search, MCP servers, skills and the sandbox come from stored settings (14.7d).

use std::sync::Arc;

use seshat_agent_tools::ToolRegistry;
use seshat_tools_code::git::Git;
use seshat_tools_files::fs::{self, FileStates, Grep};
use seshat_tools_process::process::Writable;
use seshat_tools_process::shell::{Bash, Shell, ShellKind};
use seshat_web_fetch::{WebCrawl, WebFetch, WebFetchBatch, WebMap, WebSitemap};
use seshat_web_search::WebSearch;

use crate::turn::{ToolEnv, ToolFactory};

/// The folders commands may write besides their own: those granted to `files` for writing, when each starts.
pub(crate) fn writable(files: &FileStates) -> Writable {
    let files = files.clone();
    Writable::new(move || files.writable_folders())
}

/// The shells offered here: the system's best, and `PowerShell` beside it on Windows.
pub(crate) fn shells() -> Vec<Shell> {
    let first = Shell::detect();
    let second = if cfg!(windows) && first.kind == ShellKind::Posix {
        Shell::detect_powershell()
    } else {
        None
    };
    std::iter::once(first).chain(second).collect()
}

/// The standard tools; the shells and git run through the turn's executor (a sandbox, when there is one), the shells
/// with its jobs.
///
/// # Errors
/// A tool cannot be registered or the web client cannot be built.
pub fn standard_tools(env: &ToolEnv<'_>) -> seshat_core_types::Result<ToolRegistry> {
    let mut tools = ToolRegistry::new();
    // A clone shares the session's file states; it adds the hook for this turn's tools only.
    let files = match env.language_servers {
        Some(servers) => env.files.clone().with_after_write(servers.after_write()),
        None => env.files.clone(),
    };
    fs::register_all_with(&mut tools, &files)?;
    seshat_tools_documents::register_documents(&mut tools, &files)?;
    seshat_tools_calc::register(&mut tools)?;
    tools.register_typed(env.repo_maps.tool(files.clone()))?;
    tools.register_typed(Grep::default().with_states(files))?;
    if let Some(servers) = env.language_servers {
        tools.register_typed(servers.tool())?;
    }
    // In a guest the host's shell path means nothing: the guest's own `sh` runs the commands (every image has one).
    let guest = env.executor.is_some_and(|executor| executor.in_guest());
    let offered = if guest { vec![Shell::posix("sh")] } else { shells() };
    for shell in offered {
        let shell = Bash::new(shell)
            .with_jobs(env.jobs.clone())
            .with_writable(writable(env.files));
        tools.register_typed(match env.executor {
            Some(executor) => shell
                .with_executor(Arc::clone(executor))
                .with_note(&crate::permissions::access::confined_note()),
            None => shell,
        })?;
    }
    env.jobs.register(&mut tools)?;
    let git = match env.executor {
        Some(executor) => Git::new().with_executor(Arc::clone(executor)),
        None => Git::new(),
    }
    .with_writable(writable(env.files));
    for tool in git.tools() {
        tools.register(tool)?;
    }
    let mut fetch = WebFetch::new(Arc::clone(env.egress))?.with_cache(env.fetch_cache.clone());
    if let Some(browser) = env.browser {
        fetch = fetch.with_renderer(std::sync::Arc::new(browser.clone()));
    }
    // A batch, a crawl and a map read pages the way one fetch does, and share its cache.
    tools.register_typed(WebFetchBatch::new(fetch.clone()))?;
    tools.register_typed(WebCrawl::new(fetch.clone()))?;
    tools.register_typed(WebMap::new(fetch.clone()))?;
    tools.register_typed(WebSitemap::new(fetch.clone()))?;
    tools.register_typed(fetch)?;
    if let Some(browsers) = env.browser_sessions {
        for tool in browsers.tools(env.session.as_str()) {
            tools.register(tool)?;
        }
    }
    if !env.search.is_empty() {
        let mut search =
            WebSearch::new(Arc::clone(env.egress), env.search.to_vec())?.with_cache(env.search_cache.clone());
        if let Some(guard) = env.search_guard {
            search = search.with_guard(Arc::clone(guard));
        }
        tools.register_typed(search)?;
    }
    Ok(tools)
}

/// The default [`ToolFactory`] of a host: [`standard_tools`].
#[must_use]
pub fn standard_factory() -> ToolFactory {
    Arc::new(standard_tools)
}
