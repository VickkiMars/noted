use crate::types::{CoreError, CoreResult, ModelStatus};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct ModelSpec {
    pub id: String,
    pub name: String,
    pub description: String,
    pub filename: String,
    pub url: String,
    pub expected_bytes: u64,
    pub expected_sha256: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ModelManager {
    models_dir: PathBuf,
    specs: Vec<ModelSpec>,
}

impl ModelManager {
    pub fn new(models_dir: PathBuf, specs: Vec<ModelSpec>) -> Self {
        Self { models_dir, specs }
    }

    pub fn with_defaults(models_dir: PathBuf) -> Self {
        let specs = vec![
            ModelSpec {
                id: "silero-vad".into(),
                name: "Silero VAD".into(),
                description: "Detects speech start and pause boundaries locally.".into(),
                filename: "silero_vad.onnx".into(),
                url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx".into(),
                expected_bytes: 2_327_524,
                expected_sha256: None,
            },
            ModelSpec {
                id: "whisper-tiny-en".into(),
                name: "Whisper tiny.en".into(),
                description: "On-device English speech-to-text transcription.".into(),
                filename: "sherpa-onnx-whisper-tiny.en.tar.bz2".into(),
                url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-whisper-tiny.en.tar.bz2".into(),
                expected_bytes: 113_000_000,
                expected_sha256: None,
            },
        ];
        Self::new(models_dir, specs)
    }

    pub fn list_status(&self, fetch_remote_sizes: bool) -> CoreResult<Vec<ModelStatus>> {
        let mut statuses = Vec::with_capacity(self.specs.len());
        for spec in &self.specs {
            let local = self.models_dir.join(&spec.filename);
            let installed = local.is_file();
            let remote_bytes = if fetch_remote_sizes {
                fetch_content_length(&spec.url)
            } else {
                None
            };
            statuses.push(ModelStatus {
                id: spec.id.clone(),
                name: spec.name.clone(),
                description: spec.description.clone(),
                expected_bytes: spec.expected_bytes,
                remote_bytes,
                installed,
                local_path: local.to_string_lossy().into_owned(),
            });
        }
        Ok(statuses)
    }

    pub fn model_path(&self, model_id: &str) -> CoreResult<PathBuf> {
        let spec = self.find_spec(model_id)?;
        Ok(self.models_dir.join(&spec.filename))
    }

    pub fn download_model<F>(&self, model_id: &str, mut on_progress: F) -> CoreResult<ModelStatus>
    where
        F: FnMut(u64, Option<u64>),
    {
        let spec = self.find_spec(model_id)?.clone();
        fs::create_dir_all(&self.models_dir)?;

        let final_path = self.models_dir.join(&spec.filename);
        let part_path = self.models_dir.join(format!("{}.part", spec.filename));

        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(60))
            .build();

        let response = agent
            .get(&spec.url)
            .call()
            .map_err(|e| CoreError::Network(format!("failed to download {}: {e}", spec.id)))?;

        let total_bytes = response
            .header("Content-Length")
            .and_then(|v| v.parse::<u64>().ok());

        let result = (|| -> CoreResult<()> {
            let mut reader = response.into_reader();
            let mut file = File::create(&part_path)?;
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 32 * 1024];
            let mut downloaded: u64 = 0;

            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n])?;
                hasher.update(&buf[..n]);
                downloaded += n as u64;
                on_progress(downloaded, total_bytes);
            }
            file.sync_all()?;

            if let Some(expected_len) = total_bytes {
                if downloaded != expected_len {
                    return Err(CoreError::Network(format!(
                        "truncated download for {}: got {downloaded} of {expected_len} bytes",
                        spec.id
                    )));
                }
            }

            if let Some(expected_hash) = &spec.expected_sha256 {
                let actual = hex::encode(hasher.finalize());
                if !actual.eq_ignore_ascii_case(expected_hash) {
                    return Err(CoreError::ChecksumMismatch {
                        expected: expected_hash.clone(),
                        actual,
                    });
                }
            }

            fs::rename(&part_path, &final_path)?;
            Ok(())
        })();

        if let Err(err) = result {
            let _ = fs::remove_file(&part_path);
            return Err(err);
        }

        let actual_size = fs::metadata(&final_path)?.len();
        Ok(ModelStatus {
            id: spec.id,
            name: spec.name,
            description: spec.description,
            expected_bytes: spec.expected_bytes,
            remote_bytes: Some(actual_size),
            installed: true,
            local_path: final_path.to_string_lossy().into_owned(),
        })
    }

    fn find_spec(&self, model_id: &str) -> CoreResult<&ModelSpec> {
        self.specs
            .iter()
            .find(|s| s.id == model_id)
            .ok_or_else(|| CoreError::InvalidInput(format!("unknown model id: {model_id}")))
    }
}

fn fetch_content_length(url: &str) -> Option<u64> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(5))
        .build();
    let resp = agent.head(url).call().ok()?;
    resp.header("Content-Length")?.parse::<u64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::net::TcpListener;
    use std::thread;
    use tempfile::tempdir;

    fn spawn_single_response_server(status: &str, body: Vec<u8>, advertized_len: Option<usize>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let status_line = status.to_string();

        thread::spawn(move || {
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut first_line = String::new();
                let _ = reader.read_line(&mut first_line);
                // Drain headers
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 2 {
                    line.clear();
                }

                let len = advertized_len.unwrap_or(body.len());
                let header = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(header.as_bytes());
                if !first_line.starts_with("HEAD ") {
                    let _ = stream.write_all(&body);
                }
                let _ = stream.flush();
            }
        });

        format!("http://{addr}/model.onnx")
    }

    #[test]
    fn ac4_1_reports_uninstalled_models_and_remote_size_without_downloading() {
        let dir = tempdir().unwrap();
        let payload = b"fake-silero-model-bytes".to_vec();
        let url = spawn_single_response_server("200 OK", payload.clone(), None);

        let mgr = ModelManager::new(
            dir.path().to_path_buf(),
            vec![ModelSpec {
                id: "silero-vad".into(),
                name: "Silero VAD".into(),
                description: "VAD".into(),
                filename: "silero_vad.onnx".into(),
                url,
                expected_bytes: payload.len() as u64,
                expected_sha256: None,
            }],
        );

        let statuses = mgr.list_status(true).unwrap();
        assert_eq!(statuses.len(), 1);
        assert!(!statuses[0].installed);
        assert_eq!(statuses[0].remote_bytes, Some(payload.len() as u64));
        assert!(!dir.path().join("silero_vad.onnx").exists());
    }

    #[test]
    fn ac4_2_verified_download_atomically_installs_model() {
        let dir = tempdir().unwrap();
        let payload = b"verified-whisper-weights-0123456789".to_vec();
        let expected_sha = hex::encode(Sha256::digest(&payload));
        let url = spawn_single_response_server("200 OK", payload.clone(), None);

        let mgr = ModelManager::new(
            dir.path().to_path_buf(),
            vec![ModelSpec {
                id: "whisper-tiny-en".into(),
                name: "Whisper tiny.en".into(),
                description: "ASR".into(),
                filename: "whisper.onnx".into(),
                url,
                expected_bytes: payload.len() as u64,
                expected_sha256: Some(expected_sha),
            }],
        );

        let mut last_progress = 0;
        let status = mgr
            .download_model("whisper-tiny-en", |dl, _| {
                last_progress = dl;
            })
            .unwrap();

        assert!(status.installed);
        assert_eq!(last_progress, payload.len() as u64);
        assert!(dir.path().join("whisper.onnx").exists());
        assert!(!dir.path().join("whisper.onnx.part").exists());
        assert_eq!(fs::read(dir.path().join("whisper.onnx")).unwrap(), payload);
    }

    #[test]
    fn ac4_3_checksum_mismatch_or_http_error_cleans_part_and_leaves_no_final_file() {
        let dir = tempdir().unwrap();
        let payload = b"corrupted-model-payload".to_vec();
        let url = spawn_single_response_server("200 OK", payload, None);

        let mgr = ModelManager::new(
            dir.path().to_path_buf(),
            vec![ModelSpec {
                id: "silero-vad".into(),
                name: "Silero VAD".into(),
                description: "VAD".into(),
                filename: "silero_vad.onnx".into(),
                url,
                expected_bytes: 23,
                expected_sha256: Some("0000000000000000000000000000000000000000000000000000000000000000".into()),
            }],
        );

        let err = mgr.download_model("silero-vad", |_, _| {}).unwrap_err();
        assert!(matches!(err, CoreError::ChecksumMismatch { .. }));
        assert!(!dir.path().join("silero_vad.onnx").exists());
        assert!(!dir.path().join("silero_vad.onnx.part").exists());

        // Path traversal / unknown id rejected
        let bad_id = mgr.download_model("../evil", |_, _| {}).unwrap_err();
        assert!(matches!(bad_id, CoreError::InvalidInput(_)));
    }
}
