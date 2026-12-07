# Resource Catalog 23.4

`uipath-resource-catalog` nhận sự kiện thư mục, tài nguyên và liên kết. Dịch vụ lưu chúng trong SQL Server và cho phép tra cứu theo quyền của người gọi.

| Giao diện | Hành vi đã port |
| --- | --- |
| `POST /api/messagebus` | Nhận CloudEvents 1.0 dạng structured JSON. Hỗ trợ tạo, sửa, xóa folder và entity, gắn tag cho entity, liên kết và gỡ liên kết entity với folder. |
| `GET /Entities`, `GET /Entities/{entityType}` | Phân trang qua `skip` và `take`. Lọc theo folder đã chọn và loại tài nguyên được phép xem. |
| `GET /Entities/Search?name=...` | Tìm theo một phần tên trong các folder người gọi được đọc. |
| `GET /Entities/{entityKey}/Dependencies` | Trả tài nguyên được tham chiếu mà người gọi có quyền xem. Tài nguyên nguồn cũng phải nằm trong phạm vi truy cập. |
| `GET /health`, `GET /api/status/version` | Kiểm tra kết nối và các bảng bắt buộc, hoặc đọc thông tin phiên bản. |

## Chạy

Từ `src/rust`, chạy `cargo run -p orchestrator-catalog --bin uipath-resource-catalog -- catalog.json`. Một cấu hình cho listener loopback có dạng sau.

```json
{
  "bind": "127.0.0.1:18446",
  "databaseEnv": "UIPATH_SQL_CONNECTION",
  "authority": "https://localhost:18444/identity",
  "caPem": "identity-ca.pem",
  "audience": "catalog",
  "s2sAudience": "catalog-s2s"
}
```

`databaseEnv` là tên biến môi trường chứa chuỗi kết nối ADO cho database có schema `resx` của UiPath 23.4. Mặc định dịch vụ đọc quyền Orchestrator từ schema `dbo` trong cùng database. Khi dữ liệu được triển khai trên hai database, đặt `orchestratorDatabaseEnv` thành tên biến môi trường chứa kết nối đến database Orchestrator. Kết nối thứ hai chỉ cần quyền đọc cho các bảng tenant, folder, người dùng và phân quyền. `caPem` tùy chọn bổ sung CA của Identity. Để phục vụ HTTPS trực tiếp, khai báo `tlsCertificate` và `tlsPrivateKey` là đường dẫn PEM. Đường dẫn tương đối tính từ file cấu hình.

Khi đọc, client gửi bearer có scope `RCS.FolderAuthorization`, hai header `X-UiPath-Internal-AccountId` và `X-UiPath-Internal-TenantId`, cùng một header folder khi cần. Account và tenant phải khớp claim đã ký `account_id` và `prt_id`. Dịch vụ kiểm tra quyền của client hoặc user trong các bảng `dbo` của Orchestrator. Danh sách `grants` tùy chọn trong cấu hình chỉ thu hẹp quyền SQL. Các selector hỗ trợ GUID, ID Orchestrator và đường dẫn đầy đủ. Header `X-UIPATH-FolderPath-Encoded` sử dụng Base64 UTF-16LE. [UiPath 23.4 – Building API requests](https://docs.uipath.com/orchestrator/standalone/2023.4/api-guide/building-api-requests)

Khi publish, dùng client credentials có audience dành cho S2S và scope `MB.Subscriber.ResourceCatalog`. Body có media type `application/cloudevents+json`. Ví dụ sau liên kết một entity và một folder đã tạo trong cùng partition.

```json
{
  "specversion": "1.0",
  "id": "asset-folder-change-17",
  "source": "/orchestrator",
  "type": "com.uipath.resourcecatalog.entity.linked",
  "time": "2026-01-01T00:00:00Z",
  "tenantid": "00000000-0000-4000-8000-000000000011",
  "data": {
    "FolderKey": "00000000-0000-4000-8000-000000000022",
    "EntityKey": "00000000-0000-4000-8000-000000000031",
    "AccountKey": "00000000-0000-4000-8000-000000000012",
    "EntityType": "Asset"
  }
}
```

Sự kiện tạo hoặc cập nhật entity nhận trường `tags`, chẳng hạn `[{"name":"Bộ phận","value":"Kế toán"},{"name":"Đã duyệt"}]`. Khi cập nhật, bỏ qua trường này hoặc gửi `null` để giữ các tag đang gắn, gửi `[]` để gỡ tất cả. Tên và giá trị hiển thị giữ nguyên cách viết ban đầu. Khóa tìm kiếm rút gọn khoảng trắng và chuyển thành chữ thường theo quy tắc của bản 23.4. Sự kiện cập nhật giữ các liên kết folder hiện có. Dùng sự kiện link hoặc unlink để thay đổi liên kết.

## Lưu trữ và đối chiếu

- Schema được kiểm tra qua `sys.tables`, `sys.columns`, index và khóa ngoại của database UiPath 23.4. Các câu lệnh ghi dùng `resx.Ledger`, `Entities`, `Folders`, `EntityFolders`, `EntityDependencies`, `Tags`, `EntityTags`, `TagLabels` và `TagValues` trong cùng transaction. Các bảng `resx` phải tồn tại trước khi khởi động.
- `UiPath.Orchestrator.ResourceCatalog.dll` của bản cài có SHA-256 `26993d3a6897776c24c73093df6bc0c5c847298bbccd41318dcee9ff635bac07`. Đã gọi trực tiếp `FolderScopedEntityLedgerEvent.BuildResxEntity`, `FolderLinkLedgerEvent.BuildResxEntity` và bộ ánh xạ quyền bằng các GUID giả lập. `folderKey` của entity và `FolderKey` của bản tin link đều là GUID.
- `ResourceCatalog/UiPath.ResourceCatalogService.Web.Api.dll` có SHA-256 `9a9006bdb4f6703c8462cebd319cea0eef7051d0c52fbfa38e9ccc8a3d32a732`. `EntitiesController`, `MessageBusController`, `HttpContextExtensions`, XML cùng phiên bản và `UiPath.ResourceCatalogService.Client.dll` xác định route, scheme và header. `MessageBusController.ReceiveMessage` kiểm tra bản tin đã nhận theo tenant, tên sự kiện và ID.
- Đã gọi `Tag.Normalize` trong `UiPath.ResourceCatalogService.DataAccess.EntityFramework.dll` với chuỗi Unicode. `EntitiesService.InsertAsync`, `UpdateInternalAsync` và `SearchService.MapToDtoAsync` trong `UiPath.ResourceCatalogService.Application.dll` xác định cách xử lý tag trùng, tag bị bỏ qua và dữ liệu tag trả về.
- Có thể chạy `cargo test -p orchestrator-catalog` cho các kiểm tra không dùng SQL. Để chạy cả kiểm thử ghi, đặt `CATALOG_TEST_DB` thành chuỗi kết nối tới **bản sao thử nghiệm** đúng schema, rồi chạy `cargo test -p orchestrator-catalog -- --include-ignored`. Bài thử kiểm tra rollback, gửi lại đồng thời, phân trang, mở lại kết nối, thêm/gỡ liên kết và tag, cùng cách ly tenant. Để kiểm tra mô hình hai database, đặt thêm `CATALOG_TEST_ORCHESTRATOR_DB` đến một bản sao khác đã có dữ liệu từ `crates/orchestrator-core/tests/seed-23.4.sql` và `tests/folder-access-23.4.sql`. Bài thử xác nhận hai database có tên khác nhau, tra folder theo ID và đường dẫn, đọc asset bằng quyền SQL của `port-test` và từ chối client chưa đăng ký.

## Phạm vi tương thích

Luồng native hiện phục vụ folder có quyền trực tiếp trong SQL. Phần còn lại của Resource Catalog gồm truy vấn resource cấp tenant/account, các API quản trị tag độc lập, API nội bộ `/Search` của service account, cấp phát tenant, transport message bus kiểu cũ và worker chuyển tiếp ledger. Với bản đã port, việc ghi ledger và cập nhật các bảng tài nguyên hoàn tất trước khi trả HTTP 200. Bản 23.4 gốc có thể cập nhật các bảng sau khi nhận bản tin.
