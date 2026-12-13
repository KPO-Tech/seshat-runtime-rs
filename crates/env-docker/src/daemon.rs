//! What the container place needs of a Docker daemon, as a small trait, and the one implementation that talks to a real
//! daemon through `bollard`.
//!
//! The trait is the seam the offline tests use: a fake daemon records the requests it receives, so the shape of a hardened
//! container and of an exec is checked without a Docker.

use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;

use bollard::Docker;
use bollard::exec::StartExecResults;
use bollard::models::{ContainerCreateBody, ExecConfig, NetworkCreateRequest, VolumeCreateRequest};
use bollard::query_parameters::{
    CreateContainerOptionsBuilder, ListContainersOptionsBuilder, ListNetworksOptionsBuilder, ListVolumesOptionsBuilder,
    RemoveContainerOptionsBuilder, RemoveVolumeOptions, StopContainerOptionsBuilder,
};
use futures_util::StreamExt as _;
use seshat_tools_process::process::Stream;
use tokio::io::AsyncWriteExt as _;

/// What went wrong talking to the daemon, as the daemon or the client said it.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct DockerError(pub String);

impl DockerError {
    fn of(error: &impl std::fmt::Display) -> Self {
        Self(error.to_string())
    }
}

/// The future of a call to the daemon.
pub type DockerFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, DockerError>> + Send + 'a>>;

/// What the daemon says about itself, probed once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DaemonInfo {
    /// The server's version.
    pub server_version: String,
    /// The operating system of the containers (`linux` is the one this place supports).
    pub os_type: String,
    /// Whether the daemon itself runs without root, which makes a container escape less costly.
    pub rootless: bool,
    /// What the daemon reports of its security options (`seccomp`, `rootless`, `userns`).
    pub security_options: Vec<String>,
}

/// A network the daemon made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkInfo {
    /// Its id.
    pub id: String,
    /// The address of the host on it, where a proxy for the containers on it can listen.
    pub gateway: Option<IpAddr>,
}

/// A command to run inside a container.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExecRequest {
    /// The program and its arguments.
    pub cmd: Vec<String>,
    /// `NAME=value`, nothing else: the host's variables mean nothing inside.
    pub env: Vec<String>,
    /// The directory inside, when it is not the container's.
    pub working_dir: Option<String>,
    /// The user inside, when it is not the container's.
    pub user: Option<String>,
    /// Whether standard input is attached.
    pub stdin: bool,
}

/// How an exec stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExecStatus {
    /// Whether it still runs.
    pub running: bool,
    /// Its exit code once it ended.
    pub exit_code: Option<i64>,
    /// Its process id, seen from the daemon's machine.
    pub pid: Option<i64>,
}

/// The calls the place makes. Each is one request to the daemon.
pub trait Daemon: Send + Sync {
    /// Reaches the daemon and says what it is. Failing is how "no Docker here" shows.
    fn probe(&self) -> DockerFuture<'_, DaemonInfo>;
    /// Makes a container (not started) and returns its id.
    fn create<'a>(&'a self, name: &'a str, body: ContainerCreateBody) -> DockerFuture<'a, String>;
    /// Starts it.
    fn start<'a>(&'a self, id: &'a str) -> DockerFuture<'a, ()>;
    /// Stops it, giving it a moment to end.
    fn stop<'a>(&'a self, id: &'a str) -> DockerFuture<'a, ()>;
    /// Removes it, with its anonymous volumes, even when it runs.
    fn remove<'a>(&'a self, id: &'a str) -> DockerFuture<'a, ()>;
    /// The ids of the containers (running or not) that carry this label.
    fn list_by_label<'a>(&'a self, label: &'a str) -> DockerFuture<'a, Vec<String>>;
    /// Makes an internal network (no route out of the host, whatever the containers do) and says its gateway.
    fn create_network<'a>(&'a self, name: &'a str, labels: HashMap<String, String>) -> DockerFuture<'a, NetworkInfo>;
    /// The gateway address of a network made earlier.
    fn network_gateway<'a>(&'a self, id: &'a str) -> DockerFuture<'a, Option<IpAddr>>;
    /// Removes a network.
    fn remove_network<'a>(&'a self, id: &'a str) -> DockerFuture<'a, ()>;
    /// The ids of the networks that carry this label.
    fn list_networks_by_label<'a>(&'a self, label: &'a str) -> DockerFuture<'a, Vec<String>>;
    /// Makes a named volume (nothing happens when it exists already).
    fn create_volume<'a>(&'a self, name: &'a str, labels: HashMap<String, String>) -> DockerFuture<'a, ()>;
    /// The names of the volumes that carry this label.
    fn list_volumes_by_label<'a>(&'a self, label: &'a str) -> DockerFuture<'a, Vec<String>>;
    /// Removes a volume (the daemon refuses one that a container uses).
    fn remove_volume<'a>(&'a self, name: &'a str) -> DockerFuture<'a, ()>;
    /// Prepares a command inside a running container and returns its exec id.
    fn exec_create<'a>(&'a self, id: &'a str, request: ExecRequest) -> DockerFuture<'a, String>;
    /// Runs a prepared exec to the end of its output, handing each piece of output to `sink`. `stdin`, when given, is
    /// written then closed. Dropping this future leaves the process running: the caller then kills it.
    fn exec_run<'a>(
        &'a self,
        exec: &'a str,
        stdin: Option<Vec<u8>>,
        sink: &'a mut (dyn FnMut(Stream, &[u8]) + Send),
    ) -> DockerFuture<'a, ()>;
    /// How an exec stands.
    fn exec_status<'a>(&'a self, exec: &'a str) -> DockerFuture<'a, ExecStatus>;
}

/// A real daemon, reached through the local socket (or the named pipe on Windows).
#[derive(Clone)]
pub struct BollardDaemon {
    docker: Docker,
}

impl BollardDaemon {
    /// Connects to the daemon the environment points at (`DOCKER_HOST`), else the default local socket. Connecting does not
    /// reach the daemon: [`Daemon::probe`] does.
    ///
    /// # Errors
    /// The address of the daemon cannot be used.
    pub fn connect() -> Result<Self, DockerError> {
        let docker = Docker::connect_with_local_defaults().map_err(|error| DockerError::of(&error))?;
        Ok(Self { docker })
    }
}

impl std::fmt::Debug for BollardDaemon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BollardDaemon")
    }
}

impl Daemon for BollardDaemon {
    fn probe(&self) -> DockerFuture<'_, DaemonInfo> {
        Box::pin(async move {
            let version = self.docker.version().await.map_err(|error| DockerError::of(&error))?;
            let info = self.docker.info().await.map_err(|error| DockerError::of(&error))?;
            let security_options = info.security_options.unwrap_or_default();
            Ok(DaemonInfo {
                server_version: version.version.unwrap_or_default(),
                os_type: info.os_type.unwrap_or_default(),
                rootless: security_options.iter().any(|option| option.contains("rootless")),
                security_options,
            })
        })
    }

    fn create<'a>(&'a self, name: &'a str, body: ContainerCreateBody) -> DockerFuture<'a, String> {
        Box::pin(async move {
            let options = CreateContainerOptionsBuilder::new().name(name).build();
            let made = self
                .docker
                .create_container(Some(options), body)
                .await
                .map_err(|error| DockerError::of(&error))?;
            Ok(made.id)
        })
    }

    fn start<'a>(&'a self, id: &'a str) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            self.docker
                .start_container(id, None::<bollard::query_parameters::StartContainerOptions>)
                .await
                .map_err(|error| DockerError::of(&error))?;
            Ok(())
        })
    }

    fn stop<'a>(&'a self, id: &'a str) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            let options = StopContainerOptionsBuilder::new().t(2).build();
            self.docker
                .stop_container(id, Some(options))
                .await
                .map_err(|error| DockerError::of(&error))?;
            Ok(())
        })
    }

    fn remove<'a>(&'a self, id: &'a str) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            let options = RemoveContainerOptionsBuilder::new().v(true).force(true).build();
            self.docker
                .remove_container(id, Some(options))
                .await
                .map_err(|error| DockerError::of(&error))?;
            Ok(())
        })
    }

    fn list_by_label<'a>(&'a self, label: &'a str) -> DockerFuture<'a, Vec<String>> {
        Box::pin(async move {
            let filters = std::collections::HashMap::from([("label".to_owned(), vec![label.to_owned()])]);
            let options = ListContainersOptionsBuilder::new().all(true).filters(&filters).build();
            let found = self
                .docker
                .list_containers(Some(options))
                .await
                .map_err(|error| DockerError::of(&error))?;
            Ok(found.into_iter().filter_map(|container| container.id).collect())
        })
    }

    fn create_network<'a>(&'a self, name: &'a str, labels: HashMap<String, String>) -> DockerFuture<'a, NetworkInfo> {
        Box::pin(async move {
            let request = NetworkCreateRequest {
                name: name.to_owned(),
                driver: Some("bridge".to_owned()),
                // The point of the network: nothing on it can reach anything outside.
                internal: Some(true),
                attachable: Some(false),
                labels: Some(labels),
                ..NetworkCreateRequest::default()
            };
            let made = self
                .docker
                .create_network(request)
                .await
                .map_err(|error| DockerError::of(&error))?;
            let gateway = self.network_gateway(&made.id).await?;
            Ok(NetworkInfo { id: made.id, gateway })
        })
    }

    fn network_gateway<'a>(&'a self, id: &'a str) -> DockerFuture<'a, Option<IpAddr>> {
        Box::pin(async move {
            let inspected = self
                .docker
                .inspect_network(id, None::<bollard::query_parameters::InspectNetworkOptions>)
                .await
                .map_err(|error| DockerError::of(&error))?;
            Ok(inspected
                .ipam
                .and_then(|ipam| ipam.config)
                .into_iter()
                .flatten()
                .find_map(|config| config.gateway.and_then(|gateway| gateway.parse().ok())))
        })
    }

    fn remove_network<'a>(&'a self, id: &'a str) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            self.docker
                .remove_network(id)
                .await
                .map_err(|error| DockerError::of(&error))
        })
    }

    fn list_networks_by_label<'a>(&'a self, label: &'a str) -> DockerFuture<'a, Vec<String>> {
        Box::pin(async move {
            let filters = HashMap::from([("label".to_owned(), vec![label.to_owned()])]);
            let options = ListNetworksOptionsBuilder::new().filters(&filters).build();
            let found = self
                .docker
                .list_networks(Some(options))
                .await
                .map_err(|error| DockerError::of(&error))?;
            Ok(found.into_iter().filter_map(|network| network.id).collect())
        })
    }

    fn create_volume<'a>(&'a self, name: &'a str, labels: HashMap<String, String>) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            let request = VolumeCreateRequest {
                name: Some(name.to_owned()),
                labels: Some(labels),
                ..VolumeCreateRequest::default()
            };
            self.docker
                .create_volume(request)
                .await
                .map(|_| ())
                .map_err(|error| DockerError::of(&error))
        })
    }

    fn list_volumes_by_label<'a>(&'a self, label: &'a str) -> DockerFuture<'a, Vec<String>> {
        Box::pin(async move {
            let filters = HashMap::from([("label".to_owned(), vec![label.to_owned()])]);
            let options = ListVolumesOptionsBuilder::new().filters(&filters).build();
            let found = self
                .docker
                .list_volumes(Some(options))
                .await
                .map_err(|error| DockerError::of(&error))?;
            Ok(found
                .volumes
                .unwrap_or_default()
                .into_iter()
                .map(|volume| volume.name)
                .collect())
        })
    }

    fn remove_volume<'a>(&'a self, name: &'a str) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            self.docker
                .remove_volume(name, None::<RemoveVolumeOptions>)
                .await
                .map_err(|error| DockerError::of(&error))
        })
    }

    fn exec_create<'a>(&'a self, id: &'a str, request: ExecRequest) -> DockerFuture<'a, String> {
        Box::pin(async move {
            let config = ExecConfig {
                attach_stdin: Some(request.stdin),
                attach_stdout: Some(true),
                attach_stderr: Some(true),
                tty: Some(false),
                // Never privileged: a command cannot ask the daemon for more than the container has.
                privileged: Some(false),
                env: Some(request.env),
                cmd: Some(request.cmd),
                user: request.user,
                working_dir: request.working_dir,
                ..ExecConfig::default()
            };
            let made = self
                .docker
                .create_exec(id, config)
                .await
                .map_err(|error| DockerError::of(&error))?;
            Ok(made.id)
        })
    }

    fn exec_run<'a>(
        &'a self,
        exec: &'a str,
        stdin: Option<Vec<u8>>,
        sink: &'a mut (dyn FnMut(Stream, &[u8]) + Send),
    ) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            let started = self
                .docker
                .start_exec(exec, None)
                .await
                .map_err(|error| DockerError::of(&error))?;
            let StartExecResults::Attached { mut output, mut input } = started else {
                return Err(DockerError("the exec was started detached".to_owned()));
            };
            if let Some(bytes) = stdin {
                input.write_all(&bytes).await.map_err(|error| DockerError::of(&error))?;
            }
            // Closing the input is what lets a program that reads to the end finish.
            input.shutdown().await.map_err(|error| DockerError::of(&error))?;
            while let Some(frame) = output.next().await {
                match frame.map_err(|error| DockerError::of(&error))? {
                    bollard::container::LogOutput::StdErr { message } => sink(Stream::Stderr, &message),
                    bollard::container::LogOutput::StdOut { message }
                    | bollard::container::LogOutput::Console { message } => {
                        sink(Stream::Stdout, &message);
                    }
                    bollard::container::LogOutput::StdIn { .. } => {}
                }
            }
            Ok(())
        })
    }

    fn exec_status<'a>(&'a self, exec: &'a str) -> DockerFuture<'a, ExecStatus> {
        Box::pin(async move {
            let inspected = self
                .docker
                .inspect_exec(exec)
                .await
                .map_err(|error| DockerError::of(&error))?;
            Ok(ExecStatus {
                running: inspected.running.unwrap_or(false),
                exit_code: inspected.exit_code,
                pid: inspected.pid,
            })
        })
    }
}
