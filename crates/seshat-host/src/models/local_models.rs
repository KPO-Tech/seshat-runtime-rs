//! Every model on this machine in one list, and how to delete one (15.7b).
//!
//! Two places hold models: Ollama (which keeps its own copies) and the models folder (GGUF files, which llama.cpp runs).
//! A model imported from the folder into Ollama is in both: it is one row with two engines, and each copy can be
//! deleted on its own.

use std::path::{Path, PathBuf};

use futures_util::future::join_all;
use serde::Serialize;
use seshat_core_types::{Error, ErrorKind};
use seshat_model_local::gguf::read_summary;
use seshat_model_local::huggingface::quantisation_of;
use seshat_model_local::{Capability, LocalEngine, LocalModel};

use crate::host::Host;
use crate::models::downloads::ollama_name;
use crate::models::title_model::TITLE_MODELS;

/// One model, wherever it is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct LocalModelEntry {
    /// The name to show: the file's, or the one Ollama knows it by.
    pub name: String,
    /// The engines that hold it: `ollama`, `llamacpp`.
    pub engines: Vec<&'static str>,
    /// Where it came from: `huggingface`, `ollama` (its library), or `local` (a file nobody says where from).
    pub origin: &'static str,
    /// The Hugging Face repository, when it is known.
    pub repo: Option<String>,
    /// What the host uses it for, besides chatting: `titles`.
    pub purpose: Option<&'static str>,
    /// The size on disk, in bytes (the file's, or Ollama's).
    pub size: u64,
    /// The quantisation (`Q4_K_M`).
    pub quantisation: Option<String>,
    /// The family or architecture (`gemma3`, `bert`).
    pub family: Option<String>,
    /// The number of parameters, as a label (`270M`, `3.2B`).
    pub parameters: Option<String>,
    /// The longest context, in tokens.
    pub context_max: Option<u64>,
    /// The size of its vectors (or hidden state).
    pub embedding_size: Option<u64>,
    /// What it can do: `text`, `vision`, `embeddings`, `tools`, `reasoning`, `audioin`, `audioout`.
    pub capabilities: Vec<String>,
    /// The file in the models folder, relative to it (the key to delete it by).
    pub file: Option<String>,
    /// The name in Ollama (the key to delete it by).
    pub ollama_name: Option<String>,
    /// Whether an engine has it loaded now.
    pub running: bool,
}

/// `22565376` to `22M`, `3212749824` to `3.2B`.
fn parameter_label(count: u64) -> String {
    if count >= 1_000_000_000 {
        // Tenths of a billion, rounded: no floating point.
        let tenths = (count + 50_000_000) / 100_000_000;
        if tenths >= 100 {
            format!("{}B", (tenths + 5) / 10)
        } else {
            format!("{}.{}B", tenths / 10, tenths % 10)
        }
    } else {
        format!("{}M", (count + 500_000) / 1_000_000)
    }
}

fn capability_names(model: &LocalModel) -> Vec<String> {
    model
        .capabilities
        .iter()
        .map(|c: &Capability| format!("{c:?}").to_lowercase())
        .collect()
}

/// The repository a folder of the models folder stands for: `owner--name` is `owner/name`.
fn repo_of_folder(folder: &str) -> Option<String> {
    let (owner, name) = folder.split_once("--")?;
    (!owner.is_empty() && !name.is_empty()).then(|| format!("{owner}/{name}"))
}

fn from_ollama(listed: &LocalModel, described: Option<&LocalModel>, running: bool) -> LocalModelEntry {
    let model = described.unwrap_or(listed);
    let repo = listed
        .name
        .strip_prefix("hf.co/")
        .map(|rest| rest.split(':').next().unwrap_or(rest).to_owned());
    LocalModelEntry {
        name: listed.name.clone(),
        engines: vec!["ollama"],
        origin: if repo.is_some() { "huggingface" } else { "ollama" },
        repo,
        purpose: None,
        size: listed.size.unwrap_or(0),
        quantisation: model.quantisation.clone(),
        family: model.family.clone().or_else(|| model.architecture.clone()),
        parameters: model.parameters.map(parameter_label),
        context_max: model.context_max,
        embedding_size: model.embedding_size,
        capabilities: capability_names(model),
        file: None,
        ollama_name: Some(listed.name.clone()),
        running,
    }
}

fn from_file(dir: &Path, file: &crate::models::llama_server::ModelFile, running: bool) -> LocalModelEntry {
    let relative = file.path.strip_prefix(dir).unwrap_or(&file.path);
    let repo = relative
        .components()
        .next()
        .filter(|_| relative.components().count() > 1)
        .and_then(|c| repo_of_folder(&c.as_os_str().to_string_lossy()));
    let summary = read_summary(&file.path).unwrap_or_default();
    let architecture = summary.architecture.clone();
    let embeds = architecture
        .as_deref()
        .is_some_and(|a| a.contains("bert") || a.contains("embed"))
        || file.name.to_lowercase().contains("embed");
    LocalModelEntry {
        name: file.name.clone(),
        engines: vec!["llamacpp"],
        origin: if repo.is_some() { "huggingface" } else { "local" },
        repo,
        purpose: TITLE_MODELS.iter().find(|m| m.file == file.name).map(|_| "titles"),
        size: file.size,
        quantisation: quantisation_of(&file.name),
        family: architecture,
        parameters: summary.size_label,
        context_max: summary.context_length,
        embedding_size: summary.embedding_length,
        capabilities: vec![if embeds { "embeddings" } else { "text" }.to_owned()],
        file: Some(relative.to_string_lossy().replace('\\', "/")),
        ollama_name: None,
        running,
    }
}

impl Host {
    /// Every model on this machine: Ollama's, and the files of the models folder, a model in both as one row.
    pub async fn local_models(&self) -> Vec<LocalModelEntry> {
        let mut rows = match self.ollama_engine() {
            Ok(engine) => {
                let (listed, loaded) = tokio::join!(engine.installed(), engine.loaded());
                let listed = listed.unwrap_or_default();
                let loaded = loaded.unwrap_or_default();
                let described = join_all(listed.iter().map(|m| engine.describe(&m.name))).await;
                listed
                    .iter()
                    .zip(described)
                    .map(|(m, d)| {
                        let running = loaded.iter().any(|l| l.name == m.name);
                        from_ollama(m, d.ok().as_ref(), running)
                    })
                    .collect()
            }
            Err(_) => Vec::new(),
        };
        let dir = self.models_dir();
        let running_file = self.llama_server_status().await.model;
        for file in self.llama_models() {
            let running = running_file.as_deref() == Some(file.path.as_path());
            let mut entry = from_file(&dir, &file, running);
            // The same model in Ollama: an import is named after its repository and quantisation.
            let imported = entry
                .repo
                .as_deref()
                .map(|repo| ollama_name(repo, entry.quantisation.as_deref()));
            if let Some(name) = imported
                && let Some(at) = rows
                    .iter()
                    .position(|r| r.engines == ["ollama"] && r.ollama_name.as_deref() == Some(name.as_str()))
            {
                let theirs = rows.remove(at);
                entry.engines.push("ollama");
                entry.ollama_name = theirs.ollama_name;
                entry.running |= theirs.running;
                entry.family = entry.family.or(theirs.family);
                entry.context_max = entry.context_max.or(theirs.context_max);
                for capability in theirs.capabilities {
                    if !entry.capabilities.contains(&capability) {
                        entry.capabilities.push(capability);
                    }
                }
            }
            rows.push(entry);
        }
        rows.sort_by_key(|r| r.name.to_lowercase());
        rows
    }

    /// Deletes one copy of a model: the file of the models folder (`file`, as the list gives it) or the model of Ollama
    /// (`ollama`). A model the engine runs is refused.
    ///
    /// # Errors
    /// Neither is given, the file is not a GGUF of the models folder, a server runs it, or the deletion fails.
    pub async fn delete_local_model(&self, file: Option<&str>, ollama: Option<&str>) -> seshat_core_types::Result<()> {
        match (file, ollama) {
            (Some(file), _) => self.delete_model_file(file).await,
            (None, Some(name)) => self.delete_ollama_model(name).await,
            (None, None) => Err(Error::new(ErrorKind::InvalidInput, "say which model to delete")),
        }
    }

    /// The file `relative` names, when it is a GGUF inside the models folder.
    fn model_file(&self, relative: &str) -> seshat_core_types::Result<PathBuf> {
        let refused = || Error::new(ErrorKind::InvalidInput, "that is not a model file of the models folder");
        let relative = Path::new(relative);
        if relative.is_absolute()
            || relative
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
            || !relative.extension().is_some_and(|e| e.eq_ignore_ascii_case("gguf"))
        {
            return Err(refused());
        }
        let dir = self.models_dir();
        let path = dir.join(relative);
        let (real, root) = (
            path.canonicalize().map_err(|_| refused())?,
            dir.canonicalize().map_err(|_| refused())?,
        );
        if real.starts_with(&root) && real.is_file() {
            Ok(path)
        } else {
            Err(refused())
        }
    }

    async fn delete_model_file(&self, relative: &str) -> seshat_core_types::Result<()> {
        let path = self.model_file(relative)?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // A title model goes through its own deletion: its server holds the file.
        if let Some(title) = TITLE_MODELS.iter().find(|m| m.file == name) {
            self.delete_title_model(title.id).await?;
        } else {
            let status = self.llama_server_status().await;
            if status.model.as_deref().and_then(|m| m.canonicalize().ok()) == path.canonicalize().ok() {
                return Err(Error::new(
                    ErrorKind::InvalidInput,
                    "llama.cpp runs this model: stop it first",
                ));
            }
            std::fs::remove_file(&path)
                .map_err(|e| crate::util::storage("the model could not be deleted".to_owned(), e))?;
        }
        // The folder of the repository goes when it is empty.
        if let Some(folder) = path.parent()
            && folder != self.models_dir()
        {
            let _ = std::fs::remove_dir(folder);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{parameter_label, repo_of_folder};

    #[test]
    fn labels_and_folders() {
        assert_eq!(parameter_label(22_565_376), "23M");
        assert_eq!(parameter_label(3_212_749_824), "3.2B");
        assert_eq!(parameter_label(70_553_706_560), "71B");
        assert_eq!(
            repo_of_folder("OleFranz--Chat-Titles-230M-GGUF").as_deref(),
            Some("OleFranz/Chat-Titles-230M-GGUF")
        );
        assert!(repo_of_folder("plain").is_none());
    }
}
