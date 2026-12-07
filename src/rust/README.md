# UiPath Orchestrator 23.4 bằng Rust

Workspace này có ba chương trình Rust độc lập. Orchestrator xử lý yêu cầu nghiệp vụ, Identity Server cấp token và Resource Catalog lưu thông tin tài nguyên cùng các liên kết. Cả ba dùng SQL Server với schema 23.4 đã tồn tại. Các chương trình có thể chạy cạnh bản .NET trong một môi trường thử nghiệm.

| Chương trình | Luồng đã triển khai | Dữ liệu |
| --- | --- | --- |
| `uipath-orchestrator` | Tìm release, tạo và dừng job, thống kê trạng thái. Đọc queue, thêm và tra cứu giao dịch. Tạo, đọc, sửa, xóa asset và chia sẻ giữa các folder. | `dbo`, gồm cả bảng quyền, sự kiện và ledger |
| `uipath-identity` | OAuth `client_credentials`, ký access token RS256, công bố OIDC discovery và JWKS. API đã đăng ký có thể kiểm tra hiệu lực và scope của token qua `/connect/introspect`. | `identity` |
| `uipath-resource-catalog` | Nhận CloudEvents, lưu entity, tag, quan hệ phụ thuộc và liên kết với folder. Tìm theo quyền và xử lý sự kiện gửi lại. | `resx` và quyền folder từ `dbo`, có thể nằm ở hai database |

Danh sách nghiệp vụ đã đối chiếu, các giới hạn và phần còn lại của bản port nằm trong [bản đồ chức năng](MAP.md).

## Chạy kiểm thử

Chạy các lệnh sau từ thư mục `src/rust`. Bộ kiểm thử đầu-cuối cần Python 3, OpenSSL, Docker và một database SQL Server 23.4 có đủ schema `dbo`, `identity`, `resx`. Trên máy phân tích, bản schema đầy đủ nằm trong database `UiPath` của container `mssql-mssql-1`.

```powershell
cargo build --workspace --locked
cargo test --workspace --locked
python tests/e2e.py --source UiPath --container mssql-mssql-1 --rust-tests
```

GitHub Actions chạy các bài Rust cần SQL trong job riêng. Để chạy lại job này từ `src/rust`, dùng `python tests/ci_sql_tests.py` trên máy có Docker với Linux containers. Script khởi tạo SQL Server 2022 từ fixture cấu trúc `tests/schema-23.4-ci.sql`, nạp dữ liệu tổng hợp và xóa container khi hoàn tất.

Lệnh Python dùng `DBCC CLONEDATABASE` với `NO_STATISTICS, NO_QUERYSTORE` để sao chép cấu trúc SQL Server và nạp dữ liệu tổng hợp. Tùy chọn `--rust-tests` chạy cả các ca Rust cần SQL và tạo thêm một database tạm cho ca Catalog tra quyền qua database Orchestrator riêng. Bài thử đầu-cuối khởi động ba tiến trình qua HTTPS, lấy token, tra release, tạo và dừng job, thêm giao dịch vào queue và kiểm tra lỗi tham chiếu trùng. Nó còn kiểm tra quyền đọc asset qua hai folder trước và sau khi chia sẻ, cập nhật và gỡ liên kết. Cuối bài thử, script dừng các tiến trình và xóa các database và login do nó tạo. [Bài thử đầu-cuối](tests/e2e.py) · [Tạo bản sao schema](tests/sql_fixture.py)

Để kiểm tra hợp đồng HTTP, khởi động Orchestrator gốc và bản Rust, rồi chạy lệnh dưới đây với URL của hai deployment. Khi chúng dùng hai Identity Server riêng, truyền issuer của từng bên để so sánh `WWW-Authenticate`. Đặt `UIPATH_REFERENCE_CA` nếu máy chạy thử cần thêm CA cho HTTPS. Rust Anything ghi hai lần trên bản gốc và phát lại trên bản Rust để đối chiếu mã HTTP, header và body của các yêu cầu đọc.

```powershell
python tests/http_reference.py https://localhost:18443 https://localhost:28080 --reference-authority https://localhost:18443/identity --candidate-authority https://localhost:28081/identity
```

## Cấu hình dịch vụ

Các tệp trong `config` là ví dụ cho một deployment trên loopback dùng HTTPS. Sao chép chúng vào thư mục cấu hình riêng. Đặt CA và chứng thư TLS ở đường dẫn chỉ định. Identity dùng thêm một khóa ký RSA riêng. Thay tenant GUID, client của publisher, issuer và hai audience của Catalog bằng các giá trị đăng ký trong deployment. [Identity](config/identity.example.json) · [Resource Catalog](config/catalog.example.json) · [Orchestrator](config/orchestrator.example.json)

Các biến `UIPATH_IDENTITY_SQL`, `UIPATH_ORCHESTRATOR_SQL`, `UIPATH_CATALOG_SQL` chứa chuỗi kết nối SQL Server dạng ADO. Khi cả ba schema nằm trong cùng database, các biến có thể dùng cùng đích kết nối. Khi `resx` nằm riêng, Catalog dùng `orchestratorDatabaseEnv` để tra quyền trong `dbo`. `UIPATH_CATALOG_PUBLISHER_SECRET` là secret của confidential client đã được cấp scope `MB.Subscriber.ResourceCatalog`. Client gọi API dùng scope nghiệp vụ và role trong folder. Các ví dụ dùng cổng 28080–28082 để chạy song song với lab.

Mở một terminal cho mỗi dịch vụ. Ví dụ bên dưới giả sử các tệp cấu hình riêng nằm trong thư mục `D:\uipath-rust-config`.

```powershell
$env:UIPATH_IDENTITY_CONFIG = 'D:\uipath-rust-config\identity.json'
$env:UIPATH_IDENTITY_BIND = '127.0.0.1:28081'
$env:UIPATH_IDENTITY_TLS_CERT = 'D:\uipath-rust-config\localhost-chain.pem'
$env:UIPATH_IDENTITY_TLS_KEY = 'D:\uipath-rust-config\localhost-tls-key.pem'
cargo run --locked --bin uipath-identity
```

```powershell
cargo run --locked --bin uipath-resource-catalog -- 'D:\uipath-rust-config\catalog.json'
```

```powershell
cargo run --locked --bin uipath-orchestrator -- 'D:\uipath-rust-config\orchestrator.json'
```

Khi thay đổi liên kết asset, Orchestrator ghi dữ liệu và sự kiện vào `dbo.Ledger` cùng một transaction. Publisher gửi sự kiện đến `/api/messagebus` bằng token riêng. Bài thử dừng Catalog, tạo asset, chờ SQL ghi nhận lần gửi lỗi, rồi khởi động lại cả Orchestrator và Catalog. Asset xuất hiện ở đúng folder sau khi publisher gửi lại. Thứ tự gửi được giữ theo tenant. [Mã giao sự kiện](app/src/delivery.rs)

Giá trị mặc định `asset_encryption_enabled=true` giữ chính sách bảo vệ asset. Bản port hỗ trợ ghi giá trị Text, Bool, Integer toàn cục ở deployment đã xác định tính năng `Features.DataEncryption.Assets` tắt. Bộ kiểm thử chọn `false` cho dữ liệu tổng hợp của nó. [Mã xử lý asset](app/src/assets.rs)
