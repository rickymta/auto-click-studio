# AutoClick Studio

Phần mềm auto click cho Windows, viết bằng Rust + Tauri 2 (giao diện Vite + TypeScript).

## Chức năng

| Nhóm | Chức năng |
|---|---|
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
- `src-tauri/src/lib.rs` — lệnh Tauri, global hotkey, ẩn/hiện cửa sổ
- `src/` — giao diện và lưu cài đặt
