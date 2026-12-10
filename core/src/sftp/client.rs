//! SFTP接続・アップロード。2026-12-11、`russh`+`russh-sftp`から依存なしの
//! 同期実装`rstd-ssh`(aon-co-jp/RStd)へ置き換えた。公開関数は従来どおり
//! `async`で、中のブロッキング処理は`spawn_blocking`で実行する。
//!
//! ホスト鍵検証はTOFU(`known_hosts.rs`)で行う。初回接続はフィンガー
//! プリントを記録して許可、以後は記録済み値との一致を必須とする。

use std::sync::Arc;

use rstd_ssh::client::{self, ChannelMsg, Handle};
use rstd_ssh::sftp::SftpSession;
use rstd_ssh::{PrivateKey, PublicKey};

use super::known_hosts::{self, TrustOutcome};
use super::SftpError;

struct TofuHostKeyVerifier {
    host: String,
    port: u16,
    outcome: Arc<std::sync::Mutex<Option<TrustOutcome>>>,
    /// ホスト鍵を拒否した理由(記録済みと今回のフィンガープリント等)。
    rejection: Arc<std::sync::Mutex<Option<String>>>,
}

impl client::Handler for TofuHostKeyVerifier {
    fn check_server_key(&mut self, key: &PublicKey) -> rstd_ssh::Result<bool> {
        // 既存のknown_hostsとの互換のため、旧版と同じ「SHA256:」接頭辞なしの形式で照合する。
        let fingerprint = key.fingerprint();
        let fingerprint = fingerprint.strip_prefix("SHA256:").unwrap_or(&fingerprint).to_string();
        match known_hosts::verify_or_trust(&self.host, self.port, &fingerprint) {
            Ok(outcome) => {
                *self.outcome.lock().unwrap() = Some(outcome);
                Ok(true)
            }
            Err(e) => {
                *self.rejection.lock().unwrap() = Some(e.to_string());
                Ok(false)
            }
        }
    }
}

pub struct UploadResult {
    pub remote_path: String,
    pub bytes_written: u64,
    pub host_key_trust: TrustOutcome,
    /// `exec_after_upload`を指定した場合のコマンド実行結果。
    pub exec_output: Option<ExecOutput>,
}

pub struct ExecOutput {
    pub exit_status: Option<u32>,
    pub stdout: String,
    pub stderr: String,
}

fn conn_err(e: impl std::fmt::Display) -> SftpError {
    SftpError::Connection(e.to_string())
}

fn sftp_err(e: impl std::fmt::Display) -> SftpError {
    SftpError::Sftp(e.to_string())
}

fn connect_and_authenticate(
    host: &str,
    port: u16,
    username: &str,
    key_pair: &PrivateKey,
) -> Result<(Handle, TrustOutcome), SftpError> {
    let outcome_slot = Arc::new(std::sync::Mutex::new(None));
    let rejection_slot = Arc::new(std::sync::Mutex::new(None));
    let handler = TofuHostKeyVerifier {
        host: host.to_string(),
        port,
        outcome: outcome_slot.clone(),
        rejection: rejection_slot.clone(),
    };
    let config = Arc::new(client::Config::default());
    let mut session = client::connect(config, (host, port), handler).map_err(|e| {
        if let Some(reason) = rejection_slot.lock().unwrap().take() {
            return SftpError::Connection(reason);
        }
        SftpError::Connection(format!("接続に失敗しました({e})"))
    })?;
    let outcome = outcome_slot
        .lock()
        .unwrap()
        .take()
        .ok_or_else(|| SftpError::Connection("ホスト鍵検証が実行されませんでした".into()))?;
    if !session.authenticate_publickey(username, key_pair).map_err(conn_err)? {
        return Err(SftpError::Connection(
            "公開鍵認証に失敗しました(サーバー側にauthorized_keysが未登録の可能性)".into(),
        ));
    }
    Ok((session, outcome))
}

fn open_sftp(session: &mut Handle) -> Result<SftpSession<'_>, SftpError> {
    let mut channel = session.channel_open_session().map_err(conn_err)?;
    channel.request_subsystem(true, "sftp").map_err(conn_err)?;
    SftpSession::new(channel).map_err(sftp_err)
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, SftpError> + Send + 'static,
) -> Result<T, SftpError> {
    tokio::task::spawn_blocking(f).await.map_err(|e| SftpError::Connection(e.to_string()))?
}

/// 公開鍵認証でSSH接続し、SFTPで1ファイルをアップロードする。
/// `exec_after_upload`を指定すると、アップロード完了後にそのコマンドを
/// SSH経由で実行する(例: `audiocafe-tokyo-rust`のような`include_str!`
/// でコンパイル時埋め込みされるサイトの再ビルド・再起動用)。
pub async fn upload_file(
    host: &str,
    port: u16,
    username: &str,
    key_pair: PrivateKey,
    remote_path: &str,
    content: &[u8],
    exec_after_upload: Option<&str>,
) -> Result<UploadResult, SftpError> {
    let (host, username, remote_path) = (host.to_string(), username.to_string(), remote_path.to_string());
    let content = content.to_vec();
    let cmd = exec_after_upload.map(str::to_string);
    blocking(move || {
        let (mut session, host_key_trust) = connect_and_authenticate(&host, port, &username, &key_pair)?;
        {
            let mut sftp = open_sftp(&mut session)?;
            sftp.write(&remote_path, &content).map_err(sftp_err)?;
            sftp.close().map_err(sftp_err)?;
        }
        let exec_output = match cmd.as_deref() {
            Some(cmd) if !cmd.trim().is_empty() => Some(run_command(&mut session, cmd)?),
            _ => None,
        };
        let _ = session.disconnect(11, "bye", "");
        Ok(UploadResult { remote_path, bytes_written: content.len() as u64, host_key_trust, exec_output })
    })
    .await
}

/// 既存のSFTP接続(公開鍵認証済み)を使って、リモートの
/// `~/.ssh/authorized_keys` に公開鍵を1行追記する
/// (QRコードで受け取った他端末の公開鍵をサーバーへ登録する用途)。
pub async fn append_authorized_key(
    host: &str,
    port: u16,
    username: &str,
    key_pair: PrivateKey,
    public_key_line: &str,
) -> Result<UploadResult, SftpError> {
    let (host, username, line) = (host.to_string(), username.to_string(), public_key_line.trim().to_string());
    blocking(move || {
        let (mut session, host_key_trust) = connect_and_authenticate(&host, port, &username, &key_pair)?;
        let remote_path = ".ssh/authorized_keys";
        let result = {
            let mut sftp = open_sftp(&mut session)?;
            let mut existing = sftp.read(remote_path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            let result = if existing.lines().any(|l| l.trim() == line) {
                UploadResult {
                    remote_path: remote_path.to_string(),
                    bytes_written: 0,
                    host_key_trust,
                    exec_output: Some(ExecOutput {
                        exit_status: Some(0),
                        stdout: "この公開鍵は既にauthorized_keysに登録済みです(重複追記をスキップ)".into(),
                        stderr: String::new(),
                    }),
                }
            } else {
                if !existing.is_empty() && !existing.ends_with('\n') {
                    existing.push('\n');
                }
                existing.push_str(&line);
                existing.push('\n');
                sftp.write(remote_path, existing.as_bytes()).map_err(sftp_err)?;
                UploadResult {
                    remote_path: remote_path.to_string(),
                    bytes_written: line.len() as u64,
                    host_key_trust,
                    exec_output: None,
                }
            };
            sftp.close().map_err(sftp_err)?;
            result
        };
        let _ = session.disconnect(11, "bye", "");
        Ok(result)
    })
    .await
}

fn run_command(session: &mut Handle, command: &str) -> Result<ExecOutput, SftpError> {
    let mut channel = session.channel_open_session().map_err(conn_err)?;
    channel.exec(true, command).map_err(conn_err)?;
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut exit_status = None;
    loop {
        match channel.wait().map_err(conn_err)? {
            Some(ChannelMsg::Data { data }) => stdout.extend_from_slice(&data),
            Some(ChannelMsg::ExtendedData { data, .. }) => stderr.extend_from_slice(&data),
            Some(ChannelMsg::ExitStatus { exit_status: status }) => exit_status = Some(status),
            // 終了コードはEofの後・Closeの前に届くことが多いため、Closeまで待つ。
            Some(ChannelMsg::Close) | None => break,
            _ => {}
        }
    }
    Ok(ExecOutput {
        exit_status,
        stdout: String::from_utf8_lossy(&stdout).to_string(),
        stderr: String::from_utf8_lossy(&stderr).to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実サーバーでの通し(`--ignored`)。WEBEDITOR_TEST_SSH_HOST・_USER・_KEY
    /// (秘密鍵ファイル)・_DIR(書き込み可能なリモートの作業フォルダ)を設定する。
    #[tokio::test]
    #[ignore]
    async fn upload_and_exec_against_a_real_server() {
        let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} not set"));
        let host = var("WEBEDITOR_TEST_SSH_HOST");
        let user = var("WEBEDITOR_TEST_SSH_USER");
        let key = PrivateKey::from_openssh(&std::fs::read_to_string(var("WEBEDITOR_TEST_SSH_KEY")).unwrap()).unwrap();
        let dir = var("WEBEDITOR_TEST_SSH_DIR");
        let path = format!("{dir}/upload.txt");
        let r = upload_file(&host, 22, &user, key.clone(), &path, b"hello rstd", Some(&format!("cat {path}; echo err >&2; exit 3")))
            .await
            .unwrap();
        assert_eq!(r.bytes_written, 10);
        let out = r.exec_output.unwrap();
        assert_eq!(out.stdout, "hello rstd");
        assert_eq!(out.stderr.trim(), "err");
        assert_eq!(out.exit_status, Some(3));
    }
}
