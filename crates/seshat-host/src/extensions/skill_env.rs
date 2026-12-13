//! What a skill repository needs on the machine, and its own environment (14.10d3).
//!
//! The plan is read before anything is installed and shown to the person: the requirement files near the chosen skills,
//! the packages the app's list names, the programs to install oneself. Once the person agrees, the repository gets its
//! own Python environment and Node packages in `<data>/skill-envs/<name>`, so two repositories never share packages and
//! its scripts never use the machine's own Python. Nothing of the repository is run: only packages are installed, and
//! the install scripts of Node packages are left out. Written from what `SeshatOS` did (no code copied).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Serialize;
use tokio::io::AsyncReadExt as _;

use crate::store::tasks::TaskReporter;

/// The oldest Python a repository's skills accept when its entry names none.
pub(crate) const DEFAULT_PYTHON: &str = "3.10";
/// How long making an environment may take: a large scientific stack on a slow line.
const ENVIRONMENT_LIMIT: Duration = Duration::from_mins(30);

/// A program a skill runs that no environment can hold (LaTeX): only looked for, and named in the plan when missing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CommandNeed {
    /// What the person knows it as.
    pub name: String,
    /// Programs that show it is there; any one will do.
    pub commands: Vec<String>,
    /// How to get it.
    pub install: String,
}

impl CommandNeed {
    /// A program the skills need: its name, the programs that show it is there, how to get it.
    #[must_use]
    pub fn new<S: Into<String>>(
        name: impl Into<String>,
        commands: impl IntoIterator<Item = S>,
        install: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            commands: commands.into_iter().map(Into::into).collect(),
            install: install.into(),
        }
    }
}

/// What installing a repository will put on the machine, as the person reads it before agreeing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SkillInstallPlan {
    /// The Python environment to make.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub python: Option<PythonPlan>,
    /// The Node packages to install.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<NodePlan>,
    /// What will be downloaded besides the packages.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// What to know before agreeing (a program that is missing, a licence).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl SkillInstallPlan {
    /// Whether nothing has to be installed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.python.is_none() && self.node.is_none()
    }
}

/// The Python environment to make.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PythonPlan {
    /// The oldest Python the skills accept (`3.10`).
    pub minimum: String,
    /// Whether one that fits is on the machine (or `uv` can give one).
    pub found: bool,
    /// The Python that will be used, when one was found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The repository's requirement files that will be read, relative to it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// The packages, as the files and the app's list name them.
    pub packages: Vec<String>,
}

/// The Node packages to install.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct NodePlan {
    /// Whether Node.js is on the machine.
    pub found: bool,
    /// Its version, when found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The packages (`name@version`).
    pub packages: Vec<String>,
}

/// What the app's list adds to what a repository's files say.
#[derive(Clone, Debug, Default)]
pub(crate) struct Spec {
    pub(crate) include: Vec<String>,
    pub(crate) python_minimum: Option<String>,
    pub(crate) python_packages: Vec<String>,
    pub(crate) python_required: bool,
    pub(crate) commands: Vec<CommandNeed>,
}

/// The folders of the chosen skills: every folder holding a `SKILL.md`, or only those named.
fn skill_dirs(repo: &Path, include: &[String]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![(repo.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if dir.join("SKILL.md").is_file() {
            let name = dir
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if include.is_empty() || include.iter().any(|wanted| wanted.to_lowercase() == name) {
                found.push(dir.clone());
            }
        }
        if depth >= 4 {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            // `.claude` and `.agents` hold skills other tools use; other hidden folders and packages are skipped.
            let readable = !name.starts_with('.') || name == ".claude" || name == ".agents";
            if readable && name != "node_modules" && entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push((entry.path(), depth + 1));
            }
        }
    }
    found.sort();
    found
}

/// The file `name` in `dir` or the closest folder above it, inside the repository.
fn nearest(repo: &Path, dir: &Path, name: &str) -> Option<PathBuf> {
    let mut at = Some(dir);
    while let Some(here) = at {
        if !here.starts_with(repo) {
            return None;
        }
        let file = here.join(name);
        if file.is_file() {
            return Some(file);
        }
        at = here.parent();
    }
    None
}

/// The package a requirements line is about; none for a comment, an option or a blank line.
fn requirement_name(line: &str) -> Option<String> {
    let line = line.split('#').next().unwrap_or("").trim();
    if line.is_empty() || line.starts_with('-') {
        return None;
    }
    let end = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c)))
        .unwrap_or(line.len());
    (end > 0).then(|| line[..end].to_owned())
}

/// The dependencies of a `package.json`, as `name@version`.
fn node_dependencies(file: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    json.get("dependencies")
        .and_then(serde_json::Value::as_object)
        .map(|deps| {
            deps.iter()
                .map(|(name, version)| match version.as_str() {
                    Some(version) if !version.is_empty() => format!("{name}@{version}"),
                    _ => name.clone(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn unique_sorted(mut values: Vec<String>) -> Vec<String> {
    values.sort_by_key(|value| value.to_lowercase());
    values.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    values
}

/// A program's version line, or none when it does not run.
async fn version_of(program: &str, args: &[&str]) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    no_window(&mut command);
    let output = tokio::time::timeout(Duration::from_secs(10), command.output())
        .await
        .ok()?
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !text.is_empty()).then_some(text)
}

fn no_window(command: &mut tokio::process::Command) {
    // No console window flashing up on Windows.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    #[cfg(not(windows))]
    let _ = command;
}

/// `3.11.4` against `3.10`: whether the version is at least the minimum.
fn at_least(version: &str, minimum: &str) -> bool {
    let numbers = |text: &str| -> Vec<u32> { text.split('.').filter_map(|part| part.trim().parse().ok()).collect() };
    numbers(version) >= numbers(minimum)
}

/// A Python on the machine at least `minimum`: the command that runs it and its version.
async fn find_python(minimum: &str) -> Option<(Vec<String>, String)> {
    let probe = ["-c", "import sys; print('%d.%d.%d' % sys.version_info[:3])"];
    let mut candidates: Vec<Vec<&str>> = vec![vec!["python3"], vec!["python"]];
    if cfg!(windows) {
        // The launcher knows the installed versions; `python` may be the Store's placeholder, which runs nothing.
        candidates.insert(0, vec!["py", "-3"]);
    }
    for candidate in candidates {
        let args: Vec<&str> = candidate[1..].iter().copied().chain(probe).collect();
        if let Some(version) = version_of(candidate[0], &args).await
            && at_least(&version, minimum)
        {
            return Some((candidate.iter().map(|part| (*part).to_owned()).collect(), version));
        }
    }
    None
}

async fn find_uv() -> bool {
    version_of("uv", &["--version"]).await.is_some()
}

fn npm() -> &'static str {
    if cfg!(windows) { "npm.cmd" } else { "npm" }
}

/// Reads what the chosen skills of a downloaded repository ask for. It runs nothing of the repository, and looks for
/// the programs on the machine only to say whether they are there.
pub(crate) async fn detect(repo: &Path, spec: &Spec) -> SkillInstallPlan {
    let mut plan = SkillInstallPlan::default();
    let (mut files, mut packages, mut node_packages) = (Vec::new(), spec.python_packages.clone(), Vec::new());
    for dir in skill_dirs(repo, &spec.include) {
        if let Some(file) = nearest(repo, &dir, "requirements.txt") {
            if let Ok(relative) = file.strip_prefix(repo) {
                files.push(relative.to_string_lossy().replace('\\', "/"));
            }
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            packages.extend(text.lines().filter_map(requirement_name));
        }
        if let Some(file) = nearest(repo, &dir, "package.json") {
            node_packages.extend(node_dependencies(&file));
        }
    }
    let (files, packages, node_packages) = (
        unique_sorted(files),
        unique_sorted(packages),
        unique_sorted(node_packages),
    );
    if !packages.is_empty() || spec.python_required {
        let minimum = spec.python_minimum.clone().unwrap_or_else(|| DEFAULT_PYTHON.to_owned());
        let found = find_python(&minimum).await;
        let uv = find_uv().await;
        if found.is_none() && uv {
            plan.notes.push(format!(
                "Python {minimum} or newer is not on this machine: uv will download one and keep it for Seshat, apart from the system."
            ));
        } else if found.is_none() {
            plan.warnings.push(format!(
                "Python {minimum} or newer was not found on this machine: install it, then try again."
            ));
        }
        if packages.iter().any(|name| name.eq_ignore_ascii_case("pymupdf")) {
            plan.warnings.push(
                "PyMuPDF is licensed under the AGPL-3.0: read its terms before you redistribute anything that contains it."
                    .to_owned(),
            );
        }
        plan.python = Some(PythonPlan {
            minimum,
            found: found.is_some() || uv,
            version: found.map(|(_, version)| version),
            files,
            packages,
        });
    }
    if !node_packages.is_empty() {
        let version = version_of("node", &["--version"]).await;
        if version.is_none() {
            plan.warnings
                .push("Node.js was not found on this machine: install it, then try again.".to_owned());
        }
        if node_packages
            .iter()
            .any(|name| name.to_lowercase().starts_with("puppeteer"))
        {
            plan.warnings.push(
                "Install scripts of Node packages are not run, so puppeteer will not download its browser: skills that make PDFs with it need one installed on the machine.".to_owned(),
            );
        }
        plan.node = Some(NodePlan {
            found: version.is_some(),
            version,
            packages: node_packages,
        });
    }
    for need in &spec.commands {
        let mut found = false;
        for command in &need.commands {
            found |= which(command);
        }
        if !found {
            plan.warnings
                .push(format!("{} was not found on this machine. {}", need.name, need.install));
        }
    }
    plan
}

/// Whether `program` is on the `PATH` (with Windows' executable extensions).
fn which(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".to_owned())
            .split(';')
            .map(str::to_lowercase)
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(&path).any(|dir| {
        extensions
            .iter()
            .any(|ext| dir.join(format!("{program}{ext}")).is_file())
            || dir.join(program).is_file()
    })
}

/// The interpreter of a Python environment.
pub(crate) fn venv_python(venv: &Path) -> PathBuf {
    if cfg!(windows) {
        venv.join("Scripts").join("python.exe")
    } else {
        venv.join("bin").join("python")
    }
}

/// What the environment came to: the interpreter and the folder of the Node packages.
pub(crate) struct Made {
    pub(crate) python: Option<PathBuf>,
    pub(crate) node_modules: Option<PathBuf>,
}

/// Makes the environment the plan names in `env_dir`: the Python environment and its packages, then the Node packages.
pub(crate) async fn make(repo: &Path, env_dir: &Path, spec: &Spec, report: &TaskReporter) -> Result<Made, String> {
    let plan = detect(repo, spec).await;
    let mut made = Made {
        python: None,
        node_modules: None,
    };
    let steps = 1 + u32::from(plan.python.is_some()) + u32::from(plan.node.is_some());
    let mut step = 0;
    let work = async {
        if let Some(python) = &plan.python {
            step += 1;
            report.step(step, steps, "Making the Python environment");
            let venv = env_dir.join("python");
            make_python(repo, &venv, python, env_dir, report).await?;
            made.python = Some(venv_python(&venv));
        }
        if let Some(node) = &plan.node {
            step += 1;
            report.step(step, steps, "Installing the Node packages");
            let folder = env_dir.join("node");
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let mut args = vec![
                "install".to_owned(),
                "--ignore-scripts".to_owned(),
                "--no-audit".to_owned(),
                "--no-fund".to_owned(),
                "--prefix".to_owned(),
                folder.display().to_string(),
            ];
            args.extend(node.packages.iter().cloned());
            run(npm(), &args, Some(env_dir), &[], report).await?;
            made.node_modules = Some(folder.join("node_modules"));
        }
        step += 1;
        report.step(step, steps, "Recording the installation");
        Ok::<(), String>(())
    };
    tokio::select! {
        () = report.cancelled().cancelled() => Err("cancelled".to_owned()),
        ended = tokio::time::timeout(ENVIRONMENT_LIMIT, work) => {
            ended.unwrap_or_else(|_| Err("making the environment took too long".to_owned()))?;
            Ok(made)
        }
    }
}

async fn make_python(
    repo: &Path,
    venv: &Path,
    plan: &PythonPlan,
    env_dir: &Path,
    report: &TaskReporter,
) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(venv);
    let uv = find_uv().await;
    let base = find_python(&plan.minimum).await;
    let venv_text = venv.display().to_string();
    // uv keeps a Python it downloads apart from the system, beside the environments.
    let uv_env = [(
        "UV_PYTHON_INSTALL_DIR".to_owned(),
        env_dir.join("..").join(".python").display().to_string(),
    )];
    match (&base, uv) {
        (Some((command, _)), true) => {
            let python = command.join(" ");
            if run(
                "uv",
                &[
                    "venv".into(),
                    "--seed".into(),
                    "--python".into(),
                    python,
                    venv_text.clone(),
                ],
                None,
                &uv_env,
                report,
            )
            .await
            .is_err()
            {
                // Only a uv that could not make the environment gives way to Python's own venv.
                let _ = std::fs::remove_dir_all(venv);
                python_venv(command, &venv_text, report).await?;
            }
        }
        (Some((command, _)), false) => python_venv(command, &venv_text, report).await?,
        (None, true) => {
            run(
                "uv",
                &[
                    "venv".into(),
                    "--seed".into(),
                    "--python".into(),
                    plan.minimum.clone(),
                    venv_text.clone(),
                ],
                None,
                &uv_env,
                report,
            )
            .await?;
        }
        (None, false) => {
            return Err(format!(
                "Python {} or newer was not found on this machine",
                plan.minimum
            ));
        }
    }
    let mut args: Vec<String> = Vec::new();
    for file in &plan.files {
        args.push("-r".into());
        args.push(repo.join(file).display().to_string());
    }
    // The packages the files name are installed through the files; the others are the app's list's.
    let named_in_files: Vec<String> = plan
        .files
        .iter()
        .flat_map(|file| {
            std::fs::read_to_string(repo.join(file))
                .unwrap_or_default()
                .lines()
                .filter_map(requirement_name)
                .collect::<Vec<_>>()
        })
        .map(|name| name.to_lowercase())
        .collect();
    args.extend(
        plan.packages
            .iter()
            .filter(|name| !named_in_files.contains(&name.to_lowercase()))
            .cloned(),
    );
    if args.is_empty() {
        return Ok(());
    }
    let python = venv_python(venv).display().to_string();
    if uv {
        let mut uv_args = vec!["pip".into(), "install".into(), "--python".into(), python];
        uv_args.extend(args);
        run("uv", &uv_args, Some(repo), &uv_env, report).await
    } else {
        let mut pip = vec![
            "-m".into(),
            "pip".into(),
            "install".into(),
            "--disable-pip-version-check".into(),
            "--no-input".into(),
            "--prefer-binary".into(),
        ];
        pip.extend(args);
        run(&python, &pip, Some(repo), &[], report).await
    }
}

async fn python_venv(command: &[String], venv: &str, report: &TaskReporter) -> Result<(), String> {
    let mut args: Vec<String> = command[1..].to_vec();
    args.extend(["-m".into(), "venv".into(), venv.to_owned()]);
    run(&command[0], &args, None, &[], report).await
}

/// Runs a program, its output passed on line by line, and says what went wrong in its last line.
async fn run(
    program: &str,
    args: &[String],
    dir: Option<&Path>,
    env: &[(String, String)],
    report: &TaskReporter,
) -> Result<(), String> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    no_window(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("`{program}` could not start: {e}"))?;
    let (mut out, mut err) = (child.stdout.take(), child.stderr.take());
    let mut last = String::new();
    let (mut a, mut b) = ([0_u8; 4096], [0_u8; 4096]);
    let (mut out_open, mut err_open) = (out.is_some(), err.is_some());
    while out_open || err_open {
        let read = tokio::select! {
            read = async { out.as_mut().unwrap_or_else(|| unreachable!()).read(&mut a).await }, if out_open => {
                match read { Ok(0) | Err(_) => { out_open = false; continue } Ok(n) => String::from_utf8_lossy(&a[..n]).into_owned() }
            }
            read = async { err.as_mut().unwrap_or_else(|| unreachable!()).read(&mut b).await }, if err_open => {
                match read { Ok(0) | Err(_) => { err_open = false; continue } Ok(n) => String::from_utf8_lossy(&b[..n]).into_owned() }
            }
        };
        for line in read.split(['\r', '\n']).map(str::trim).filter(|line| !line.is_empty()) {
            report.detail(line);
            report.log(line);
            line.clone_into(&mut last);
        }
    }
    let status = child.wait().await.map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(if last.is_empty() {
            format!("`{program}` failed")
        } else {
            last
        })
    }
}

/// What a skill's instructions start with: the environment made for it, so its scripts never use the machine's own.
pub(crate) fn environment_note(python: Option<&Path>, node_modules: Option<&Path>) -> Option<String> {
    let mut lines = Vec::new();
    if let Some(python) = python {
        let python = python.display();
        lines.push(format!(
            "Python for this skill: \"{python}\". Run its Python scripts with this interpreter (never the system `python` or `python3`), and install a missing package with: \"{python}\" -m pip install <package>"
        ));
    }
    if let Some(modules) = node_modules {
        lines.push(format!(
            "Node packages for this skill are installed in \"{}\" (set NODE_PATH to it, or run Node from its parent folder).",
            modules.display()
        ));
    }
    (!lines.is_empty()).then(|| {
        format!(
            "Environment prepared when this skill was installed:\n- {}",
            lines.join("\n- ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{Spec, at_least, detect, environment_note, requirement_name};

    #[test]
    fn requirement_lines_name_their_package_and_versions_compare() {
        assert_eq!(requirement_name("pandas>=2.0 # data").as_deref(), Some("pandas"));
        assert_eq!(requirement_name("scikit-learn==1.5"), Some("scikit-learn".to_owned()));
        assert_eq!(requirement_name("-r other.txt"), None);
        assert_eq!(requirement_name("# a comment"), None);
        assert!(at_least("3.11.4", "3.10") && at_least("3.10.0", "3.10") && !at_least("3.9.18", "3.10"));
    }

    #[tokio::test]
    async fn the_plan_reads_the_chosen_skills_files_and_the_lists_packages_and_runs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        std::fs::create_dir_all(repo.join("skills/charts")).unwrap();
        std::fs::write(repo.join("skills/charts/SKILL.md"), "---\nname: charts\n---\n").unwrap();
        std::fs::write(
            repo.join("skills/requirements.txt"),
            "matplotlib>=3\n# comment\nnumpy\n",
        )
        .unwrap();
        std::fs::create_dir_all(repo.join("skills/left-out")).unwrap();
        std::fs::write(repo.join("skills/left-out/SKILL.md"), "---\nname: left-out\n---\n").unwrap();
        std::fs::write(
            repo.join("skills/left-out/package.json"),
            r#"{"dependencies":{"puppeteer":"^22"}}"#,
        )
        .unwrap();
        let spec = Spec {
            include: vec!["charts".into()],
            python_packages: vec!["pandas".into()],
            commands: vec![super::CommandNeed::new(
                "LaTeX",
                ["no-such-program-here"],
                "Install TeX Live.",
            )],
            ..Spec::default()
        };
        let plan = detect(repo, &spec).await;
        let python = plan.python.as_ref().unwrap();
        assert_eq!(python.minimum, "3.10");
        assert_eq!(python.files, ["skills/requirements.txt"]);
        assert_eq!(python.packages, ["matplotlib", "numpy", "pandas"]);
        assert!(plan.node.is_none(), "the skill left out brings nothing");
        assert!(
            plan.warnings.iter().any(|w| w.starts_with("LaTeX was not found")),
            "{:?}",
            plan.warnings
        );
    }

    #[test]
    fn the_note_names_the_interpreter_and_the_node_packages() {
        let note = environment_note(Some(std::path::Path::new("C:/envs/x/python/Scripts/python.exe")), None).unwrap();
        assert!(note.contains("python.exe") && note.contains("never the system"));
        assert!(environment_note(None, None).is_none());
    }
}
