//! Analytics (phase 32): where the full results of a data analysis are kept, and how a page reads one.
//!
//! The analytics engine (an MCP server) writes `<data folder>/analytics/<project>/results/r_<n>.json`. That folder holds the
//! cells of the person's data, so it is kept out of reach of the agent's file tools and commands whatever the list of
//! protected folders says ([`Host::secret_files`]); the engine, which runs outside the sandbox, reads and writes it, and the
//! page reads a result through [`Host::analytics_result`].

use std::path::PathBuf;

use crate::host::Host;
use crate::util::{invalid, safe_component, storage};

/// The name of the folder, in the data folder.
pub(crate) const ANALYTICS_DIR: &str = "analytics";
/// The id of the engine's MCP server record.
const ANALYTICS_SERVER: &str = "analytics";
/// The largest result a page is given.
const MAX_RESULT_BYTES: u64 = 64 * 1024 * 1024;

impl Host {
    /// The folder the analytics engine keeps its data in (hand it to the engine as `ANALYTICS_HOME`).
    #[must_use]
    pub fn analytics_dir(&self) -> PathBuf {
        let dir = self.data_dir.join(ANALYTICS_DIR);
        std::path::absolute(&dir).unwrap_or(dir)
    }

    /// Does with the dashboard of the analytics project `project` what the person's hand on the panel asks (read, change,
    /// arrange, recompute), by the engine that runs: the answer is its JSON.
    ///
    /// # Errors
    /// An id that could leave its folder, no engine running, or the engine's refusal.
    pub async fn analytics_dashboard(
        &self,
        project: &str,
        mut arguments: serde_json::Map<String, serde_json::Value>,
        cancel: &seshat_model_api::CancellationToken,
    ) -> seshat_core_types::Result<String> {
        let project = safe_component(project)?;
        let server = self
            .mcp_hub
            .server(ANALYTICS_SERVER)
            .ok_or_else(|| invalid("the analytics engine is not running"))?;
        arguments.insert("project_id".to_owned(), project.into());
        let output = server
            .call("app_dashboard", serde_json::Value::Object(arguments), cancel)
            .await;
        let text = output.text_content();
        if output.is_error {
            return Err(invalid(text));
        }
        Ok(text)
    }

    /// The text of the result `result` (`r_3`) of the analytics project `project`; `None` when there is none.
    ///
    /// # Errors
    /// An id that could leave its folder, or a result too large to give.
    pub fn analytics_result(&self, project: &str, result: &str) -> seshat_core_types::Result<Option<String>> {
        let project = safe_component(project)?;
        let result = safe_component(result)?;
        // `r_N` is a result of the analysis, `d_N` the copy a dashboard tile reads.
        let number = result
            .strip_prefix("r_")
            .or_else(|| result.strip_prefix("d_"))
            .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        if number.is_none() {
            return Err(invalid(format!("`{result}` is not a result id (`r_` and a number)")));
        }
        let file = self
            .analytics_dir()
            .join(project)
            .join("results")
            .join(format!("{result}.json"));
        let Ok(meta) = std::fs::metadata(&file) else {
            return Ok(None);
        };
        if !meta.is_file() {
            return Ok(None);
        }
        if meta.len() > MAX_RESULT_BYTES {
            return Err(invalid(format!(
                "the result is {} bytes: too large to show at once",
                meta.len()
            )));
        }
        std::fs::read_to_string(&file)
            .map(Some)
            .map_err(|failure| storage("a result cannot be read", failure))
    }
}

#[cfg(test)]
mod tests {
    use crate::Host;

    fn put(host: &Host, project: &str, name: &str, text: &str) {
        let dir = host.analytics_dir().join(project).join("results");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
    }

    #[test]
    fn a_stored_result_is_read_and_a_missing_one_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path()).unwrap();
        put(&host, "abc123", "r_1.json", "{\"id\":\"r_1\"}");
        assert_eq!(
            host.analytics_result("abc123", "r_1").unwrap().as_deref(),
            Some("{\"id\":\"r_1\"}")
        );
        assert_eq!(host.analytics_result("abc123", "r_2").unwrap(), None);
        assert_eq!(host.analytics_result("other", "r_1").unwrap(), None);
    }

    #[test]
    fn an_id_cannot_leave_the_results_folder() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path()).unwrap();
        std::fs::write(dir.path().join("secrets.json"), "{}").unwrap();
        for (project, result) in [
            ("..", "r_1"),
            ("abc", "../../secrets"),
            ("abc/..", "r_1"),
            ("abc", "r_1.json"),
            ("abc", "secrets"),
            ("abc", "r_"),
            ("abc", "r_x"),
            ("", "r_1"),
        ] {
            assert!(host.analytics_result(project, result).is_err(), "{project} {result}");
        }
    }

    #[test]
    fn the_folder_is_refused_to_commands_and_file_tools_whatever_the_list_says() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path()).unwrap();
        let folder = host.analytics_dir();
        assert!(host.secret_files().contains(&folder), "{:?}", host.secret_files());
        assert!(host.kept_apart().contains(&folder));
    }
}
