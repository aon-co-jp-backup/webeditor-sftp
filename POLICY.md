{"message":"Not Found","documentation_url":"https://docs.github.com/rest/repos/contents#get-repository-content","status":"404"}
## Versionless API の方針 / Versionless API policy (2026-11-25)
**日本語**: このリポジトリのAPIは **Versionless**(URL・パッケージ名に `v1` 等を付けず、互換性を壊さず足すだけで進化させる)。欄は足すだけ・足す欄は省略可能・知らない欄は無視・名前変更は新名を足して旧を非推奨に(期限は既定で6か月以上、使用0を確認してから削除)・enumは未知の値を許容・安全上の緊急修正は例外。既存の `.v1` は呼び出し側を壊さないよう当面残し、版なしの別名を追加して段階的に畳む。詳細・出典は [`runo/API-POLICY.md`](https://github.com/aon-co-jp/runo/blob/main/API-POLICY.md) 末尾。適用はこれから順に行う。
**English**: This repository's APIs are **Versionless**: no `v1` in URLs or package names; evolve by adding only, without breaking compatibility. Only add fields, new fields are optional, ignore unknown fields, rename by adding the new name and deprecating the old (default deadline 6 months or more, remove only after confirming zero use), tolerate unknown enum values, emergency security fixes are the exception. Existing `.v1` names stay for now so callers do not break; a versionless alias is added and `.v1` is retired in stages. Details and sources: the end of [`runo/API-POLICY.md`](https://github.com/aon-co-jp/runo/blob/main/API-POLICY.md). Rollout is step by step.

## API 方針: REST 全廃・gRPC / Connect へ
**日本語**: このリポジトリでは **REST API を新規に作らない**。ブラウザ・`curl` から呼ぶ API は **Connect の単純呼び出し**(`POST /<パッケージ>.<Service>/<Method>`、`content-type: application/json`)、サービス間は **gRPC / gRPC-web**。GraphQL は読み取り専用。既存の REST は触るときに移し、移したら旧経路は消す。JSON は RJSON(`from_str_secure` / `parse_secure`)で読む。例外は相手の規格が形を決めるもの(ACME、OAuth/OIDC のコールバック、第三者の Webhook、ヘルスチェック、静的ファイル、OTLP)のみ。迷ったら Connect。正本は [`runo/API-POLICY.md`](https://github.com/aon-co-jp/runo/blob/main/API-POLICY.md)。
**English**: This repository **does not add new REST APIs**. APIs called from browsers or `curl` use **Connect unary calls** (`POST /<package>.<Service>/<Method>`, `content-type: application/json`); service-to-service calls use **gRPC / gRPC-web**. GraphQL is read-only. Existing REST is migrated when touched and the old route is removed. Read JSON with RJSON (`from_str_secure` / `parse_secure`). Exceptions are only shapes dictated by someone else's standard (ACME, OAuth/OIDC callbacks, third-party webhooks, health checks, static files, OTLP). When in doubt, use Connect. Source of truth: the link above.

## 完成まで作り切る方針 / Finish everything policy (2026-11-27)
**日本語**: 全リポジトリで、**未確認は自動で確認し、未実施は実施し、未了は完成させる**(確認を求めず進める)。使用頻度が低いと判断される機能や、**1から作り直す大規模開発になる内容でも、やめずに最後まで開発・TEST・DEBUGする**(別の方式で済ませない、後回しにしない)。進め方: 調査(英語・日本語の検索とGitHub) → 設計 → 実装 → 実機/実データで確認 → 失敗は原因を直して再試験 → README・CLAUDE・PORTING・POLICY を日英で更新 → push。「できた」と書くのは実測した範囲だけ、確認できなかった所は「未確認」と正直に書く。例外(確認を取る): 元に戻せない削除、秘密の公開、所有者の認証・決済・実機操作が要るもの、利用者のシステム設定の変更。
**English**: In every repository, **verify what is unverified, do what is not yet done, and finish what is unfinished** automatically, without asking. Even features that look rarely used, or work that means **a large rewrite from scratch, are developed, tested and debugged to the end** (no substituting another approach, no postponing). Method: research (English and Japanese search plus GitHub) -> design -> implement -> verify on real devices or data -> fix causes and retest on failure -> update README, CLAUDE, PORTING and POLICY in Japanese and English -> push. Write "done" only for what was measured, and say "unverified" honestly for the rest. Exceptions that still need confirmation: irreversible deletions, publishing secrets, anything needing the owner's authentication, payment or real-device actions, and changes to the user's system settings.
## 2026-12-11 SFTP を russh から rstd-ssh へ / SFTP moved from russh to rstd-ssh

**日本語**: `core/src/sftp` の SSH・SFTP を `russh`+`russh-sftp`(と鍵生成用の rand 0.10)から、依存なしの同期実装 [`rstd-ssh`](https://github.com/aon-co-jp/RStd) へ置き換えた。公開関数は従来どおり `async` で、中は `spawn_blocking` で動く。`cargo tree -e normal` に russh は出ない。
- 鍵交換は mlkem768x25519-sha256(ポスト量子ハイブリッド、OpenSSH 10.0 以降の既定)を最優先、だめなら curve25519-sha256(strict KEX、Terrapin 対策)。
- ホスト鍵の TOFU(`known_hosts.rs`)と、指紋の形式(「SHA256:」なし)は従来どおり。既存の記録はそのまま使える。
- 鍵生成は rstd-ssh の `PrivateKey::generate_ed25519`(OS 乱数)、保存は openssh-key-v1(暗号化なし、OS のセキュアストレージへ)。ssh-keygen -y で読めることを確認。
- 実測: 実 VPS(OpenSSH 9.9p1)へアップロード→`exec_after_upload` で内容・標準エラー・終了コード 3 を受け取る試験(`--ignored`、`WEBEDITOR_TEST_SSH_*`)が成功。`cargo test` 18件成功(ほかに実サーバー試験1件)。
- 未確認: Tauri アプリ・VS Code 拡張からの実操作、iOS/Android 実機。`append_authorized_key` は実サーバーで未試験(同じ SFTP read/write を使う)。
- 調査と採否は RStd の PORTING.md に記録。

**English**: SSH/SFTP in `core/src/sftp` moved from `russh` + `russh-sftp` (and rand 0.10 for key generation) to the dependency-free synchronous [`rstd-ssh`](https://github.com/aon-co-jp/RStd). Public functions stay `async` and run the work in `spawn_blocking`. russh no longer appears in `cargo tree -e normal`.
- Key exchange prefers mlkem768x25519-sha256 (post-quantum hybrid, OpenSSH 10.0+ default), falling back to curve25519-sha256 (strict KEX against Terrapin).
- Host-key TOFU (`known_hosts.rs`) and the fingerprint format (no "SHA256:" prefix) are unchanged, so existing records keep working.
- Keys are generated with rstd-ssh `PrivateKey::generate_ed25519` (OS randomness) and stored as unencrypted openssh-key-v1 in the OS secure storage; ssh-keygen -y reads them.
- Measured: upload to the real VPS (OpenSSH 9.9p1), then `exec_after_upload` returning the content, stderr and exit status 3 (`--ignored`, `WEBEDITOR_TEST_SSH_*`). `cargo test`: 18 pass (plus the 1 real-server test).
- Unverified: real use from the Tauri app and VS Code extension, iOS/Android devices. `append_authorized_key` was not run against a real server (it uses the same SFTP read/write).
- Research and adopt/reject notes are in RStd's PORTING.md.
