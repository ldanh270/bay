use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{
    ffi::OsStr,
    fs::{File, OpenOptions},
    io,
    os::unix::fs::OpenOptionsExt,
};

use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::net::UnixStream;
use url::Url;

#[derive(Clone)]
pub(super) struct Client {
    socket: PathBuf,
}

pub(super) struct Error {
    pub status: Option<StatusCode>,
    message: String,
}

impl From<Error> for String {
    fn from(error: Error) -> Self {
        error.message
    }
}

impl Client {
    pub(super) fn connect(host: &OsStr) -> Result<Self, String> {
        let socket = host
            .to_str()
            .and_then(|host| host.strip_prefix("unix://"))
            .map(Path::new)
            .filter(|path| path.is_absolute())
            .ok_or("native RDOCKER_HOST must be unix:///absolute/path/to/rdocker.sock")?;
        Ok(Self {
            socket: socket.into(),
        })
    }

    pub(super) async fn get_json(&self, path: &[&str]) -> Result<Value, String> {
        self.json(Method::GET, path, &[], None).await
    }

    pub(super) async fn lock_project(&self, name: &str) -> Result<Option<File>, String> {
        let socket = match self.socket.canonicalize() {
            Ok(socket) => socket,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("engine socket {}: {error}", self.socket.display())),
        };
        let directory = socket
            .parent()
            .ok_or("engine socket requires a parent directory")?;
        let mut key = Sha256::new();
        key.update(socket.as_os_str().as_encoded_bytes());
        key.update([0]);
        key.update(name);
        let path = directory.join(format!(".compose-{:x}.lock", key.finalize()));
        tokio::task::spawn_blocking(move || -> io::Result<File> {
            let file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o600)
                .open(path)?;
            file.lock()?;
            Ok(file)
        })
        .await
        .map_err(|error| error.to_string())?
        .map(Some)
        .map_err(|error| format!("cannot lock Compose project {name}: {error}"))
    }

    pub(super) async fn json(
        &self,
        method: Method,
        path: &[&str],
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Value, String> {
        let response = self.request(method, path, query, body).await?;
        decode(response).await
    }

    pub(super) async fn request(
        &self,
        method: Method,
        path: &[&str],
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Response<Incoming>, Error> {
        let response = self
            .exchange(method, path, query, body)
            .await
            .map_err(|error| Error {
                status: None,
                message: format!("engine socket {}: {error}", self.socket.display()),
            })?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let body = decode(response).await.unwrap_or_default();
        Err(Error {
            status: Some(status),
            message: match body["message"].as_str() {
                Some(message) => format!("engine HTTP {status}: {message}"),
                None => format!("engine HTTP {status}"),
            },
        })
    }

    async fn exchange(
        &self,
        method: Method,
        path: &[&str],
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Response<Incoming>, Box<dyn std::error::Error>> {
        let mut url = Url::parse("http://localhost/rdocker/v1")?;
        url.path_segments_mut()
            .expect("HTTP URL supports path segments")
            .extend(path.iter().copied());
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query.iter().copied());
        }
        let mut request = Request::builder()
            .method(method)
            .uri(&url[url::Position::BeforePath..])
            .header(hyper::header::HOST, "localhost")
            .header(hyper::header::CONNECTION, "close");
        let bytes = if let Some(body) = body {
            request = request.header(hyper::header::CONTENT_TYPE, "application/json");
            serde_json::to_vec(body)?.into()
        } else {
            Bytes::new()
        };
        let stream =
            tokio::time::timeout(Duration::from_secs(5), UnixStream::connect(&self.socket))
                .await??;
        let (mut sender, connection) =
            hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
        tokio::spawn(async {
            let _ = connection.await;
        });
        Ok(sender.send_request(request.body(Full::new(bytes))?).await?)
    }
}

pub(super) async fn decode(response: Response<Incoming>) -> Result<Value, String> {
    let bytes = response
        .into_body()
        .collect()
        .await
        .map_err(|error| format!("could not read engine response: {error}"))?
        .to_bytes();
    serde_json::from_slice(&bytes).map_err(|error| format!("invalid engine response: {error}"))
}
