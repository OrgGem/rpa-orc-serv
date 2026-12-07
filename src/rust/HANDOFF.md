# Mốc kiểm chứng với bản cài 23.4.0

Ngày 2026-12-07, workspace chạy đạt 23/23 ca Rust trên Windows và Linux với SQL Server. Trên Windows, lượt chạy đầu-cuối dùng HTTPS, khởi động ba binary và kiểm tra cả việc phát lại sự kiện sau khi Orchestrator và Catalog dừng. Rust Anything ghi hai lượt từ bản lab và phát lại đạt 16/16 ca HTTP công khai hoặc yêu cầu đăng nhập. Danh mục OData và JSON CSDL của các nghiệp vụ đã port cũng khớp phần tương ứng trên bản gốc. Lệnh chạy lại nằm trong [hướng dẫn kiểm thử](README.md).

| Khi tiếp tục phần | Điểm bắt đầu | Điều kiện để xác nhận phần tiếp theo |
| --- | --- | --- |
| Orchestrator và Robot | Job do `StartJobs` tạo đang ở trạng thái `Pending`. Queue item đã thêm đang ở `New`. [Quy tắc job](crates/orchestrator-core/REFERENCE.md) · [Quy tắc queue](app/src/queues/REFERENCE.md) | Robot thử nghiệm nhận công việc, lấy đúng package, gửi trạng thái và kết quả. Đối chiếu cả hành vi khi mất kết nối và khi nhận lệnh dừng. |
| Identity cho người dùng | Dịch vụ đã xác minh access token có subject và đã cấp token cho ứng dụng. [Các luồng Identity](crates/orchestrator-identity/README.md) | Ghi luồng đăng nhập trình duyệt với client, redirect URI, PKCE và phương thức xác thực đã đăng ký trên IdP thử nghiệm. Kiểm tra vòng đời phiên trước khi ghép với UI. |
| Resource Catalog | Entity theo folder đi qua ledger. Tag và dependency đã có trong `resx`. [Các luồng Catalog](crates/orchestrator-catalog/README.md) | Đối chiếu tra cứu và quản trị tài nguyên ở cấp tenant/account, gồm cả quyền kế thừa và thay đổi quyền của người dùng. |

Phạm vi từng route, giới hạn mã hóa, quyền và nguồn tham chiếu nằm trong [bản đồ chức năng](MAP.md). Hai quyết định giữ nguyên cho các phần tiếp theo là chuyển cả ba dịch vụ sang Rust và đọc/ghi đúng schema SQL Server 23.4. [Quyết định chuyển đổi](DECISIONS.md)
