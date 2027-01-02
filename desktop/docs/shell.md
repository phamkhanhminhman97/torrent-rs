# Vỏ macOS của torrent-rust

Cập nhật 30/12/2026, bản 0.1.0. Các lệnh và sự kiện giữa vỏ và giao diện nằm ở [`CONTRACT.md`](../CONTRACT.md).

## Bản đồ mã

| Chỗ trong `app/src` | Việc |
|---|---|
| `main.rs` | Các lệnh giao diện gọi được, thứ tự khởi động |
| `engine.rs` | Chạy engine ở luồng riêng, chuyển lệnh, chờ engine dừng |
| `follow.rs` | Việc làm theo mỗi `View` mới, gồm thông báo, tự dừng, chống ngủ, số trên Dock |
| `finish.rs` | Nhận ra torrent vừa tải xong |
| `window.rs` | Cửa sổ, ẩn hiện, màu nền, kéo thả, nhớ kích thước |
| `menu.rs`, `prefs.rs` | Thanh menu hai ngôn ngữ, `prefs.json` |
| `intake.rs`, `single.rs` | File và link từ bên ngoài, mỗi thư mục dữ liệu chỉ một app chạy |
| `finder.rs` | Kiểm đường dẫn trước khi mở |
| `notify.rs`, `power.rs`, `quit.rs`, `log.rs` | Thông báo, chống ngủ, thoát an toàn, nhật ký |
| `fake.rs` | Engine giả cho `TORRENT_RUST_FAKE=1`, dữ liệu ở `app/fixtures/view.json` |

Dữ liệu nằm ở `~/Library/Application Support/io.github.phamkhanhminhman97.gop`. Chữ `gop` là từ tên cũ của app, Góp, đổi ngày 02/01/2027. Định danh giữ nguyên, vì đổi nó thì macOS coi là app khác, mất danh sách torrent và các quyền đã cấp. Vỏ giữ ở đó `prefs.json`, `window.txt`, `log.txt`, `app.lock` và `app.sock`, phần còn lại là của engine.

## Lệnh

```sh
cd desktop/app && cargo clippy --all-targets && cargo test
TORRENT_RUST_FAKE=1 TORRENT_RUST_DIR=/tmp/torrent-rust cargo run    # không cần mạng, không đụng dữ liệu thật
sh desktop/scripts/icon.sh                     # sau khi sửa icons/icon.svg
sh desktop/scripts/bundle.sh                   # ra desktop/dist/torrent-rust.app, lần đầu khoảng 5 phút
sh desktop/scripts/install.sh                  # đóng gói rồi chép vào /Applications
```

## Quyết định

1. **Giữ `app/Cargo.lock` trong git.** Engine ghim `js-sys` 0.3.81 cho bản web, còn Tauri kéo theo `wasm-streams` đòi bản mới hơn. Hai thứ này không bao giờ được biên dịch cho macOS, nên `stubs/wasm-streams` là một crate rỗng thế chỗ. Bỏ nó khi engine nâng `js-sys`.
2. **Thoát phải chờ engine lưu xong, tối đa 25 giây.** Engine tự cho mình 20 giây. ⌘Q, Thoát ở Dock, đăng xuất, `pkill` và Ctrl-C đi chung một đường trong `quit.rs`. Cửa sổ ẩn ngay, luồng chính không bị chặn.
3. **`View` chỉ gửi khi nhìn thấy cửa sổ.** Cửa sổ đóng, thu nhỏ, bị che kín hoặc máy khoá màn hình đều tính là không thấy. Thấy lại thì gửi bản mới nhất ngay.
4. **Kiểm tra lại file lúc mở app không tính là tải xong.** Chỉ báo khi đã thấy torrent dở dang, hoặc torrent được thêm sau lúc mở app.
5. **`open_path` không mở thứ có thể chạy.** App, script, gói cài đặt, file link và loại macOS không nhận ra thì chỉ hiện trong Finder. Không dựa vào quyền thực thi của file, vì mọi file trên ổ exFAT đều có quyền đó.
6. **Đường dẫn phải thuộc một torrent trong `View` mới nhất, hoặc là chính thư mục tải về.** File khác nằm trong thư mục tải về bị từ chối. Link tượng trưng được lần tới đích trước khi so.
7. **Không dùng plugin single instance của Tauri.** Plugin khoá theo định danh, nên bản thử sẽ gọi nhầm app thật. `single.rs` khoá theo thư mục dữ liệu.
8. **CSP không cho kiểu viết thẳng trong HTML** (`style="…"`). Đổi kiểu bằng `element.style` trong JavaScript vẫn được.
9. **torrent-rust khai báo mức `Alternate`** cho `.torrent` và `magnet:`, nên không giành chỗ của app khác. Máy chưa có app nào nhận thì macOS vẫn chọn torrent-rust.
10. **Kính thật nằm trong trang web.** `allow_glass` trong `window.rs` bật `_setUseSystemAppearance:` của WKWebView, nhờ đó CSS dùng được `-apple-visual-effect`. Đây là API chưa công bố nên mã hỏi trước khi gọi, và macOS cũ hơn 26 tự lùi về nền mờ. Cách của DaysLeft (đặt `NSGlassEffectView` dưới trang) không hợp ở đây, vì kính cần bẻ sáng chính nội dung của trang.

## Thử mà không làm phiền máy

- Luôn đặt `TORRENT_RUST_DIR`. Với `open` thì viết `open --env TORRENT_RUST_DIR=/tmp/torrent-rust …`, thiếu nó là app dùng dữ liệu thật.
- Đừng tắt app khi hộp hỏi quyền thông báo đang hiện, macOS sẽ ghi là từ chối. Đặt `"notifyDone": false` trong `prefs.json` của bản thử thì hộp đó không hiện.
- `pmset -g assertions` cho biết app có đang chống ngủ không.

## Chưa kiểm

- Hộp hỏi quyền thông báo, thông báo hiện ra và bấm vào nó. Mã theo đúng cách của DaysLeft.
- Kéo file bằng chuột từ Finder. Mới giả lập bằng cách gọi thẳng các hàm kéo thả của web view.
- Bấm đúp file `.torrent` và bấm link `magnet:` trong trình duyệt khi torrent-rust là app nhận. Mới thử bằng `open -a`.
- Đăng xuất và tắt máy khi đang tải, macOS cũ hơn 27, máy Intel.
