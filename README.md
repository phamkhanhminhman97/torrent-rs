<p align="center">
  <img src="desktop/app/icons/icon.png" width="128" alt="Icon torrent-rust">
</p>

<h1 align="center">torrent-rust</h1>

torrent-rust là app tải torrent cho macOS, viết bằng Rust. Phần tải dùng engine của [superseedr](https://github.com/Jagalite/superseedr), một app torrent chạy trong terminal. Mình giữ engine đó, làm thêm cửa sổ, thanh menu và thông báo để dùng như một app Mac bình thường. Giao diện có tiếng Việt và tiếng Anh, mặc định theo ngôn ngữ của máy.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="desktop/docs/main-dark.png">
  <img src="desktop/docs/main-light.png" alt="Danh sách torrent bên trái, torrent đang tải được 57% bên phải">
</picture>

Mảng màu mật ong phía trên vẽ từ dữ liệu đang tải. Torrent nào cũng chia thành nhiều mảnh, mảnh về tới đâu giọt mật hiện ra tới đó, đủ hết sẽ liền thành một khối. Chấm nhỏ là chỗ còn thiếu, còn vòng tròn là mảnh mà trong những người đang kết nối chưa ai có, phải chờ thêm.

## Cài đặt

```sh
git clone https://github.com/phamkhanhminhman97/torrent-rs.git && sh torrent-rs/desktop/scripts/install.sh
```

Máy cần có sẵn Command Line Tools (`xcode-select --install`) và Rust (`brew install rust`). Script build app, chép vào `/Applications` rồi mở lên. Lần đầu mất khoảng 5 phút trên M1 Pro.

Muốn cập nhật, vào thư mục `torrent-rs`, chạy `git pull && sh desktop/scripts/install.sh`. Danh sách torrent và cài đặt vẫn còn.

App đặt mức thấp nhất là macOS 13, nhưng mình mới chạy trên M1 Pro với macOS 27. Hiệu ứng kính cần macOS 26, máy cũ hơn sẽ thấy nền mờ.

## Dùng thế nào

Thả file `.torrent` vào cửa sổ, hoặc chép link magnet rồi nhấn ⌘V. App hiện danh sách file để bạn bỏ bớt thứ không cần và chọn chỗ lưu, xong mới tải. Ai lần nào cũng lưu một chỗ có thể tắt câu hỏi này trong Cài đặt.

Trong lúc tải, file nào cần trước thì đặt mức Ưu tiên. Thấy torrent đứng yên, bạn đọc dòng chữ dưới tên sẽ biết vì sao, ví dụ chưa nối được với ai có file. Giới hạn tốc độ nằm ở ô tốc độ góc trên bên phải.

Tải xong, app góp lại mảnh cho người khác tới khi bạn bấm dừng. Nếu tắt mục **Tải xong thì góp lại cho người khác** trong Cài đặt, torrent sẽ dừng ngay khi đủ file. Đóng cửa sổ không làm app dừng, nó vẫn tải tiếp cho tới khi bạn nhấn ⌘Q.

Nếu bạn dùng VPN, vào Cài đặt, mục **Chỉ dùng kết nối**, chọn kết nối của VPN. Khi VPN rớt, app ngừng tải chứ không chuyển sang mạng thường.

Khi xoá torrent, file đã tải vẫn nằm trên máy. Riêng ô xoá cả file đã tải sẽ xoá hẳn, không đưa vào Thùng rác, nên xem kỹ trước khi đánh dấu.

| Phím | Việc |
|---|---|
| ⌘N | Thêm torrent |
| ⌘F | Tìm theo tên |
| ⌘P | Tạm dừng hoặc tải tiếp |
| ⌘R | Mở trong Finder |
| ⌘⌫ | Xoá torrent |
| ⌘, | Cài đặt |

## Chỗ còn thiếu

superseedr theo dõi được RSS, cửa sổ này chưa có. Lúc tải khoảng 5 MB/s, app dùng 30 tới 60% một lõi CPU trên M1 Pro, mình chưa tối ưu chỗ đó.

Có mấy thứ mình viết rồi mà chưa thử kỹ, gồm thông báo khi tải xong, kéo file thẳng từ Finder và bấm link magnet trong trình duyệt. Mình cũng chưa thử trên máy Intel. Gặp lỗi thì mở issue giúp mình.

## Mã nguồn

Cửa sổ nằm trong [`desktop/`](desktop/), viết bằng Tauri 2 với HTML, CSS, JavaScript thuần. Chỗ nối cửa sổ với engine là [`src/desktop/`](src/desktop/). Phần còn lại của repo gần như là mã gốc của superseedr.

Trước khi sửa giao diện, bạn đọc [DESIGN.md](desktop/DESIGN.md). Phần macOS có [shell.md](desktop/docs/shell.md), phần nối với engine có [engine.md](desktop/docs/engine.md). Cách dùng superseedr trong terminal, Docker và dòng lệnh vẫn xem ở [README gốc](https://github.com/Jagalite/superseedr/blob/v1.0.18/README.md).

## Giấy phép

Repo này là bản đã sửa của superseedr v1.0.18, sửa từ tháng 12/2026. Phần lớn mã là của [Jagalite và những người đóng góp cho superseedr](https://github.com/Jagalite/superseedr/graphs/contributors). Giấy phép giữ như bản gốc, [GPL-3.0 trở lên](LICENSE).
