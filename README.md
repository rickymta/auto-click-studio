# AutoClick Studio

Phần mềm auto click cho Windows, viết bằng Rust + Tauri 2 (giao diện Vite + TypeScript).

## Chức năng

| Nhóm | Chức năng |
|---|---|
| Target | **Screen (moves mouse)**: click thật trên màn hình, con trỏ di chuyển. **Window (background)**: click thẳng vào một cửa sổ đã chọn, con trỏ không di chuyển nên người dùng vẫn thao tác bình thường; cửa sổ đích có thể nằm sau cửa sổ khác (không được thu nhỏ) |
| Settings | Chuột **Left / Right / Middle**, kiểu click **Single / Double** |
| Counter | Bật để tự dừng sau N lần click |
| Auto Click Hotkey | Tổ hợp phím (None/Ctrl/Alt/Shift…) + F1–F12, mặc định **F3** — bấm để bắt đầu / dừng, hoạt động toàn cục |
| Click Interval | Giờ, phút, giây, 1/10 s, 1/100 s, 1/1000 s (tối thiểu 1 ms) |
| Freeze Pointer | Luôn click tại vị trí con trỏ lúc bắt đầu, kể cả khi di chuột |
| Keep on Top | Cửa sổ luôn nằm trên |
| Hide AutoClick | Thu nhỏ cửa sổ khi đang click |
| Show AutoClick | Hiện lại cửa sổ khi dừng click |
| Smart Click | Bấm **Record Hotkey** (mặc định **F4**) để ghi vị trí con trỏ; khi bật Smart Click, chương trình click lần lượt qua các điểm đã ghi. **Clear** xoá danh sách |
| Trạng thái | Thanh trạng thái hiện đang chạy / đã dừng và số lần click |

Cài đặt được lưu lại giữa các lần mở. Các điểm Smart Click chỉ giữ trong phiên chạy.

### Chế độ Window (background)

- Chọn cửa sổ trong danh sách, hoặc trỏ chuột vào đúng chỗ cần click trong cửa sổ đó rồi bấm **Record Hotkey** (F4): app chọn luôn cửa sổ + điểm click.
- Chưa chọn điểm thì click giữa cửa sổ. Bật Smart Click thì click lần lượt các điểm đã chọn trong cửa sổ đó.
- Trình duyệt: click vào tab đang hiển thị trong cửa sổ được chọn. Muốn vừa auto click một tab vừa lướt web, kéo tab đó ra cửa sổ riêng.
- App gửi thông điệp chuột (`PostMessage`) vào cửa sổ, nên một số chương trình (đa số game, app đọc chuột trực tiếp) sẽ bỏ qua — khi đó dùng chế độ Screen.
- Cửa sổ đích bị đóng hoặc thu nhỏ thì app tự dừng và báo lỗi.

> Windows không cho chương trình thường gửi click vào cửa sổ chạy quyền Administrator.

## Phát triển

```powershell
pnpm install
pnpm tauri dev
```

Kiểm tra:

```powershell
pnpm build; pnpm test
cd src-tauri; cargo test
```

Đóng gói bộ cài (NSIS + MSI):

```powershell
pnpm tauri build
```

## Cấu trúc

- `src-tauri/src/config.rs` — cấu hình từ giao diện, chuyển hotkey sang accelerator
- `src-tauri/src/clicker.rs` — vòng lặp click, counter, freeze, smart click, dừng tức thì
- `src-tauri/src/input.rs` — gọi Win32 `SendInput` / `SetCursorPos`, timer 1 ms
- `src-tauri/src/window.rs` — liệt kê cửa sổ, tìm cửa sổ dưới con trỏ, click nền bằng `PostMessage`
- `src-tauri/src/lib.rs` — lệnh Tauri, global hotkey, ẩn/hiện cửa sổ
- `src/` — giao diện và lưu cài đặt
