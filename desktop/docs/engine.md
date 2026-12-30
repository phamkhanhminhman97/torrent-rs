# Cầu nối giữa engine và cửa sổ

`superseedr::desktop::run(options, requests, view, shutdown)` chạy engine của superseedr trong cùng tiến trình với app. Lệnh đi vào qua `requests`, trạng thái đi ra qua `view`. Kiểu dữ liệu nằm ở `src/desktop/model.rs`.

## Đường đi của một lệnh

1. `run` mở một luồng và một runtime riêng, nên khi nó trả về thì không còn gì của engine chạy ngầm.
2. `intake.rs` nhận lệnh theo thứ tự, đọc file .torrent, thử ghi vào thư mục, giải mã hash. Ổ đĩa chậm chỉ giữ chân bước này, việc tải vẫn chạy.
3. `engine.rs` thực hiện lệnh ngay trong vòng lặp chính của engine, phát `View` mới rồi mới trả lời. Ai nhận được câu trả lời thì đọc `View` đã thấy thay đổi.
4. Mỗi giây vòng lặp phát lại `View` một lần, chỉ khi có gì khác. `view.rs` dựng `View` từ trạng thái thật, không đọc câu chữ của bản terminal.

`detail.rs` là phần mỗi torrent gửi thêm, gồm mảnh đã có, mảnh đang về, bố cục file và giai đoạn. Các mảng bit nằm trong `Arc` và chỉ được cấp phát lại khi nội dung đổi.

## Điều giao diện và vỏ app cần biết

- `View::preview` chỉ dành cho magnet. Xem trước file .torrent thì nội dung nằm trọn trong câu trả lời.
- Mỗi lúc chỉ có một bản xem trước. Mở bản mới thì bản cũ đóng lại.
- `resume` với torrent `missing` sẽ kiểm tra lại đĩa rồi tải phần thiếu. Nếu thư mục cũng không còn thì trả lỗi.
- Engine tự dừng một torrent khi không ghi được xuống đĩa và báo ở `View::error`.
- Lúc khởi động, engine mở lại mỗi giây một torrent. Các torrent còn chờ đã có trong danh sách ở pha `checking` và vẫn nhận lệnh.
- Ctrl+C và SIGTERM cũng làm `run` kết thúc bình thường.

## File gốc đã chạm

Mọi thay đổi nằm sau feature `desktop`, trừ một nhánh không bao giờ chạy trong vòng lặp và ba hàm được mở quyền dùng trong crate.

| File | Vì sao |
|---|---|
| `Cargo.toml`, `src/lib.rs`, `src/app/mod.rs` | Khai báo feature và module |
| `src/app/native.rs`, `native/bootstrap.rs` | Gắn `engine.rs` làm module con của App để dùng được trường riêng, thêm một trường |
| `src/app/native/runtime.rs` | `run_desktop`, nhánh nhận lệnh, phát `View` mỗi giây, bỏ kiểm tra bản mới |
| `src/app/native/persistence.rs` | Magnet đang xem trước không để lại dấu vết, sửa cờ đã kiểm tra khi có file bị bỏ qua |
| `src/config/native.rs` | Gom config, data, state về `Options::home`, tắt chế độ dùng chung và biến môi trường |
| `src/native/entrypoint.rs` | Mở quyền cho khoá tiến trình, mã client, chọn kết nối mạng |
| `src/networking/` | Thử xem cổng còn trống không. Upstream có test bắt mọi socket phải tạo ở đây |
| `src/app/torrent_model.rs`, `src/telemetry/ui_telemetry.rs` | Mang `detail` từ torrent tới App |
| `src/torrent_manager/manager.rs`, `state.rs` | Dựng `detail`, từ chối metadata nguy hiểm, báo lỗi ghi đĩa, tải tiếp khi chọn lại file |

## Lỗi của upstream mà cầu nối phải tránh

- Torrent có file bị bỏ qua luôn được lưu là đã kiểm tra xong. Lần mở sau, mọi mảnh được tin là có đủ.
- Torrent đã xong không tải tiếp khi chọn lại một file từng bỏ qua.
- Bộ hẹn giờ dò file mất cứ lùi hạn mỗi vài giây nên không bao giờ dò lại.
- Đường dẫn trong torrent không được kiểm tra, nên `../` ghi được ra ngoài thư mục tải.
- Magnet chỉ lưu đường link, nên mở lại app phải chờ người khác gửi danh sách file. Cầu nối lưu thành .torrent, trừ torrent phiên bản 2.

## Chạy test

```sh
cargo test --lib --features desktop desktop::      # ánh xạ và kiểm tra đầu vào
cargo test --features desktop --test desktop      # engine thật, mỗi engine một tiến trình
```

Lệnh thứ hai mất khoảng 80 giây, chỉ dùng loopback với một tracker nhỏ nằm trong `tests/desktop.rs` và tắt DHT. Đặt `DESKTOP_TEST_LOG=1` để xem log của engine.
