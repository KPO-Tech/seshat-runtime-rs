//! The list of every model, from the models folder, and the deletion of a file in it.
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use seshat_core_types::ErrorKind;
use seshat_host::Host;

#[tokio::test]
async fn the_files_of_the_models_folder_are_listed_with_their_origin_and_deleted_safely() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    let models = host.models_dir();
    let repo_folder = models.join("OleFranz--Chat-Titles-230M-GGUF");
    std::fs::create_dir_all(&repo_folder).unwrap();
    std::fs::write(repo_folder.join("Chat-Titles-230M-q8_0.gguf"), b"not really a model").unwrap();
    std::fs::write(models.join("loose-Q4_K_M.gguf"), b"nor this one").unwrap();
    std::fs::write(models.join("notes.txt"), b"x").unwrap();

    // Ollama may or may not run on the machine that runs the test: only the files are looked at.
    let files: Vec<_> = host
        .local_models()
        .await
        .into_iter()
        .filter(|m| m.file.is_some())
        .collect();
    assert_eq!(files.len(), 2);
    let title = files.iter().find(|m| m.name == "Chat-Titles-230M-q8_0.gguf").unwrap();
    assert_eq!(title.origin, "huggingface");
    assert_eq!(title.repo.as_deref(), Some("OleFranz/Chat-Titles-230M-GGUF"));
    assert_eq!(title.purpose, Some("titles"));
    assert_eq!(title.quantisation.as_deref(), Some("Q8_0"));
    assert_eq!(title.engines, ["llamacpp"]);
    let loose = files.iter().find(|m| m.name == "loose-Q4_K_M.gguf").unwrap();
    assert_eq!(
        (loose.origin, loose.repo.as_deref(), loose.purpose),
        ("local", None, None)
    );

    // Only a GGUF that is inside the models folder goes.
    for bad in ["../notes.gguf", "notes.txt", "/etc/passwd.gguf", "missing.gguf", ""] {
        let error = host.delete_local_model(Some(bad), None).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput, "{bad}");
    }
    assert_eq!(
        host.delete_local_model(None, None).await.unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    host.delete_local_model(Some("loose-Q4_K_M.gguf"), None).await.unwrap();
    assert!(!models.join("loose-Q4_K_M.gguf").exists());
    host.delete_local_model(Some("OleFranz--Chat-Titles-230M-GGUF/Chat-Titles-230M-q8_0.gguf"), None)
        .await
        .unwrap();
    assert!(!repo_folder.exists(), "the empty folder of the repository goes too");
    assert!(models.join("notes.txt").exists());
}
