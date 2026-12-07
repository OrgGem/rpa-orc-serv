# Quyết định chuyển đổi

## 1. Phạm vi gồm cả ba dịch vụ

Người dùng yêu cầu port Orchestrator, Identity Server và Resource Catalog sang Rust. Mỗi dịch vụ có binary riêng để có thể khởi động lại, cấu hình TLS và kiểm thử độc lập. Identity cấp token cho client. Orchestrator kiểm tra token và quyền trong folder. Catalog nhận sự kiện từ Orchestrator bằng client dành cho publisher. [Các điểm vào của workspace](Cargo.toml)

## 2. Đọc và ghi đúng schema SQL Server 23.4

Người dùng chọn tương thích schema 23.4. Dịch vụ hoạt động trên các bảng hiện hữu trong `dbo`, `identity` và `resx`. Thay đổi trạng thái nghiệp vụ và ghi sự kiện liên quan được commit trong cùng transaction. Bộ thử sao chép cấu trúc database, nạp dữ liệu tổng hợp và kiểm tra kết quả qua một kết nối mới hoặc một lần khởi động lại. [Bộ thử SQL Server](tests/e2e.py)

## 3. Đối chiếu với bản cài 23.4.0

Các DLL của bản cài, Swagger v16, OData CSDL và phản hồi HTTP của lab là nguồn đối chiếu. Rust Anything hỗ trợ ghi và phát lại HTTP cho C#. Với logic nằm trong DLL, bộ thử gọi các phương thức CLR tương ứng và so sánh quy tắc hoặc kết quả lưu trữ. Các giới hạn DTO, loại folder, quyền và trạng thái triển khai được ghi theo từng nhóm nghiệp vụ. [Bản đồ chức năng](MAP.md)
