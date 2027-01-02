<!-- workspace:start -->
> Repo này nằm trong `minhman-workspace`. Trước khi làm việc, đọc [`../../AGENTS.md`](../../AGENTS.md):
> quy tắc chung cho Claude Code, Codex, Antigravity và bộ nhớ chung ở `../../ai/`.
> Về git, an toàn và công cụ, file đó thắng nếu file này nói khác.
<!-- workspace:end -->

# torrent-rust, chỉ dẫn cho agent

Repo này là [superseedr](https://github.com/Jagalite/superseedr) v1.0.18, engine BitTorrent chạy trong terminal của người khác, cộng thêm **torrent-rust**, app torrent cho macOS của người dùng chạy trên cùng engine. Tên cũ của app là Góp, đổi ngày 02/01/2027. Bản 0.1.0 cài ở `/Applications/torrent-rust.app`. Trên GitHub repo tên `torrent-rs`, **công khai**, giấy phép GPL-3.0-or-later.

## Phần nào của ai

| Chỗ | Của ai | Khi sửa |
|---|---|---|
| `desktop/` | Người dùng | App torrent-rust: `app/` là vỏ Tauri 2, `ui/` là giao diện không có bước build (chữ ở `ui/i18n.js`, chữ của thanh menu ở `app/src/menu.rs`, luôn đủ tiếng Việt và tiếng Anh), `preview/` để thử giao diện trong Chrome, `scripts/` để đóng gói |
| `src/desktop/`, `tests/desktop.rs` | Người dùng | Cầu nối giữa engine và app, chỉ có khi bật feature `desktop` |
| Các file liệt kê ở mục "File gốc đã chạm" của [`desktop/docs/engine.md`](desktop/docs/engine.md) | Upstream, đã sửa | Giữ thay đổi nhỏ và nằm sau feature `desktop`. Chạm thêm file thì ghi vào bảng đó |
| Còn lại, gồm phần khác của `src/`, `web/`, `docs/`, `agentic_plans/`, `integration_tests/`, `npm/`, `packaging/` | Upstream | Không sửa. Tài liệu ở đó nói về bản terminal. `README.md` đã viết lại cho app, không còn là bản của upstream |

Xem đúng phần người dùng đã thêm bằng `git diff --stat 5024c05b HEAD`. Commit `5024c05b` là nguyên mã superseedr v1.0.18 gộp một lần.

## Đọc gì trước

| Việc | Đọc |
|---|---|
| Vỏ app: cửa sổ, menu, Finder, thông báo, thoát | [`desktop/docs/shell.md`](desktop/docs/shell.md) |
| Lệnh và trạng thái đi giữa engine và app | [`desktop/docs/engine.md`](desktop/docs/engine.md) |
| Lệnh và sự kiện giữa vỏ và giao diện | [`desktop/CONTRACT.md`](desktop/CONTRACT.md). Kiểu dữ liệu gốc nằm ở `src/desktop/model.rs`, đổi nó thì sửa cả vỏ và giao diện |
| Giao diện, màu, lời | [`desktop/DESIGN.md`](desktop/DESIGN.md) |
| Bên trong engine | [`docs/architecture.md`](docs/architecture.md) của upstream |

## Lệnh kiểm trước khi báo xong

| Sửa ở | Chạy |
|---|---|
| `desktop/app/` | `cd desktop/app && cargo clippy --all-targets && cargo test` |
| `desktop/ui/` | `node desktop/preview/check.mjs`, bấm qua cả giao diện trong Chrome ẩn với dữ liệu giả. Kính thì phải xem trong app thật |
| `src/` | `cargo test --lib --features desktop desktop::` rồi `cargo test --features desktop --test desktop` ở gốc repo |

Đóng gói và cài bằng `desktop/scripts/bundle.sh` và `install.sh`, xem mục "Lệnh" của `shell.md`.

## Dễ sai

- Chạy thử luôn đặt `TORRENT_RUST_DIR=/tmp/<thư mục>`, thiếu nó là app dùng dữ liệu thật. `TORRENT_RUST_FAKE=1` thì chạy với engine giả, không cần mạng.
- `desktop/app` đặt thư mục build ở `~/Library/Caches/torrent-rust/target`. Chạy `cargo` ở gốc repo thì file build rơi vào `target/` trong workspace, nên đặt `CARGO_TARGET_DIR` ra ngoài trước.
- Máy này dùng Rust của Homebrew, không có `rustup`, nên `rust-toolchain.toml` của upstream không có tác dụng (02/01/2027).
- Không có CI. Workflow của upstream đã gỡ, nên các link tới `.github/workflows/` trong tài liệu upstream bị hỏng là bình thường.
- Remote `upstream` đã khoá push. Lịch sử không có mốc chung với upstream nên `git merge` thường không dùng được. Muốn lấy bản mới thì áp phần khác nhau giữa `42cebd7b` (mốc v1.0.18 của upstream) và `upstream/main`, như mục 7 của [`../yt-rs/YT-RS.md`](../yt-rs/YT-RS.md). Cách này chưa thử ở repo này.

Việc còn mở là mục "Chưa kiểm" ở cuối `desktop/docs/shell.md`.

---

Dòng dưới là chỉ dẫn gốc của upstream, vẫn áp dụng.

Don’t use real copyrighted titles/brands in tests, fixtures, screenshots, or mock UI text.
