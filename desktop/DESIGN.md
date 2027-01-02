# torrent-rust: hướng thiết kế

> Reading this as: a macOS utility for one person who downloads files and sometimes wonders why it is slow, in the language of Liquid Glass over one body of honey. Dial: ENERGY 3 / RHYTHM 2 / MOTION 2.

Bản này thay hướng gạch bông của bản đầu (30/12/2026). Người dùng muốn giao diện hiện đại hơn, và các app khác của họ đều theo Liquid Glass.

## Ý chính

Torrent chạy nhờ một *swarm*, nghĩa gốc là bầy ong. Mỗi người góp một ít, gom lại thành một khối. Vì vậy mỗi mảnh dữ liệu là **một giọt mật**. Mảnh chưa có là một chấm. Mảnh về thì chấm nở thành giọt, giọt chạm nhau thì hoà làm một. Tải xong là một khối liền.

Hình này vẽ từ dữ liệu thật. Chỗ duy nhất vẽ thêm là mép chảy phía dưới của torrent đã xong, lúc không còn gì để báo theo từng mảnh.

## Ba lớp

| Lớp | Gồm | Vì sao |
|---|---|---|
| Chất lỏng | Các mảnh, tràn mép cửa sổ, chạy luôn xuống dưới danh sách | Là dữ liệu chính, và kính cần có gì đó phía sau để bẻ sáng |
| Nội dung | Tên, trạng thái, file, người góp | Nền đặc để đọc chữ nhỏ |
| Kính | Danh sách, tốc độ, nút Cài đặt, nút quay lại | Đúng cách macOS dùng kính, chỉ cho phần điều khiển |

Phần chất lỏng nằm dưới danh sách là ảnh soi gương, không mang dữ liệu.

## Màu

Một màu có sắc duy nhất là mật ong. Còn lại là trung tính.

| Tên | Sáng | Tối | Dùng cho |
|---|---|---|---|
| Nền | #F4F5F7 | #131417 | Cửa sổ |
| Mặt | #FFFFFF | #1E2025 | Danh sách file, nhóm trong Cài đặt |
| Mực | #17181C | #F3F4F6 | Chữ chính |
| Mực nhạt | #5C606A | #A6ABB6 | Chữ phụ. Trên kính thì đậm hơn, vì mật ánh qua |
| Mật | #FFC233 tới #FF9D0A | #FFC440 tới #FF9A08 | Mảnh đã có, nút chính, công tắc bật |
| Đỏ | #B0261A | #FF8374 | Chỉ cho lỗi và xoá |

Chữ trên mật luôn là nâu đậm #2A1800, vì chữ trắng không đủ tương phản. Mật không dùng làm màu chữ.

## Chữ

Font hệ thống của macOS cho mọi thứ, vì đây là công cụ và tên file cần dễ đọc. Phần trăm lớn dùng bản bo tròn của cùng font (`ui-rounded`), hợp với giọt. Không tải font ngoài.

## Bố cục

- Danh sách chia theo việc đang diễn ra, gồm cần xem lại, đang tải, tạm dừng, đã xong. Vì vậy không cần nút lọc. Torrent xong thì trượt sang nhóm mới.
- Mỗi hàng có một lọ mật. Mực mật là phần trăm, hình bên trong là loại file.
- Torrent đang tải dành 44% chiều cao cho chất lỏng. Torrent đã xong thì khối mật co lên, nhường chỗ cho file.
- Dưới 720 px thì danh sách và chi tiết thành hai màn hình nối nhau.

## Hình khối

Bán kính theo vai trò: 20 px cho tấm kính, 16 px cho mặt nội dung, 13 px cho hàng, viên nang cho nút. Lọ mật bo kiểu `squircle` của Apple. Đổ bóng chỉ dành cho thứ nằm trên lớp khác.

## Chuyển động

- Giọt nở và hoà vào nhau bằng lò xo, chỉ khi có mảnh mới hoặc khi chọn torrent khác. Đứng yên thì không vẽ lại, nên không tốn GPU.
- Chọn torrent khác thì các giọt chảy sang hình mới, từ trái sang phải.
- Màn hình trống phản ứng theo con trỏ.
- Hộp thoại và thông báo có một nhịp vào. Tất cả tắt khi máy bật Giảm chuyển động.

## Kính

`-apple-visual-effect` của WebKit cho kính thật của macOS 26 trở lên. Đây là tính năng chưa công bố, bật bằng `_setUseSystemAppearance:` trong `app/src/window.rs`. Không có nó thì `style.css` tự lùi về nền mờ. App không lên App Store nên dùng được.

Chế độ tối phủ thêm một lớp màu nền lên kính (`--tint`), vì kính tối của macOS để mật sáng ánh qua và chữ trắng chỉ còn tương phản 2,1. Có lớp phủ thì chỗ thấp nhất là 5,1. Chrome không có kính thật nên bộ kiểm không thấy lỗi loại này. Sửa kính thì phải xem trong app, cả sáng lẫn tối, với torrent có nhiều mật.

## Lời

- Tiếng Việt và tiếng Anh, theo ngôn ngữ của máy.
- Gọi peer là "người góp", seed là "góp lại". Tiếng Anh giữ peers và seeding.
- Nút nói đúng việc nó làm. Lỗi nói nguyên nhân và cách sửa. Không dùng dấu gạch ngang dài.
