# Identity Server và xác thực Orchestrator 23.4

`uipath-identity` cấp access token cho ứng dụng đã đăng ký bằng OAuth 2.0 `client_credentials`. Các dịch vụ Rust lấy khóa công khai qua discovery, xác minh chữ ký RS256, issuer, audience, thời hạn và claim trước khi tra quyền trên SQL Server. Máy chủ công bố đúng các grant mà bản Rust xử lý. Luồng đăng nhập người dùng, authorization code, refresh token, Windows/AD và SAML còn thuộc các phần cần port.

## Cấu hình và chạy

Đặt `UIPATH_IDENTITY_CONFIG` trỏ tới một file JSON riêng của deployment. Ví dụ sau dùng schema 23.4 đã khởi tạo. `UIPATH_SQL` chứa chuỗi kết nối ADO dành cho ứng dụng. `signing_key_pem_file` trỏ tới khóa ký RSA ở dạng PEM PKCS#1 hoặc PKCS#8 với ít nhất 2048 bit. Đường dẫn tương đối được tính từ thư mục chứa file cấu hình.

```json
{
  "issuer": "https://identity.example.com/identity",
  "key_id": "identity-signing-1",
  "signing_key_pem_file": "keys/identity-signing.pem",
  "database_env": "UIPATH_SQL"
}
```

Chạy `cargo run -p orchestrator-identity --bin uipath-identity` từ `src/rust`. `UIPATH_IDENTITY_BIND` mặc định là `127.0.0.1:18444`. Đặt `UIPATH_IDENTITY_TLS_CERT` và `UIPATH_IDENTITY_TLS_KEY` để phục vụ HTTPS trực tiếp với chứng thư và khóa TLS ở dạng PEM. Với reverse proxy kết thúc TLS, tiến trình hỗ trợ HTTP trên loopback. Giá trị `issuer` là URL HTTPS mà các dịch vụ tin cậy.

| Giao diện so với issuer | Hành vi |
| --- | --- |
| `GET /.well-known/openid-configuration` | Trả issuer, địa chỉ token/JWKS, phương thức client và danh sách scope được công bố. |
| `GET /.well-known/openid-configuration/jwks` | Công bố `kid`, `kty`, `use`, `alg`, `n`, `e` của khóa ký. |
| `POST /connect/token` | Nhận form `grant_type=client_credentials` và `scope` phân cách bằng dấu cách. Hỗ trợ `client_secret_basic` và `client_secret_post`. Trả `access_token`, `token_type`, `expires_in`, `scope`. |
| `POST /connect/introspect` | Trong chế độ SQL, nhận form `token` và thông tin xác thực của API qua Basic hoặc form. Trả `active` cùng các claim chuẩn, định danh và scope của API khi token còn hiệu lực. |

Chế độ SQL xác thực client OIDC dạng confidential, access token dạng JWT, grant và shared secret còn hạn trong `identity.Clients`, `ClientGrantTypes` và `ClientSecrets`. Scope và audience được tra theo `ClientScopes`, `ApiScopes`, `ApiResourceScopes`, `ApiResources`. `ClientDetails` liên kết client với `Partitions` đang hoạt động. `AccessTokenLifetime` và `IncludeJwtId` lấy theo client. Khi Catalog cần account, cột `ClientClaims` phải có đúng một claim `account_id` hợp lệ sau khi áp dụng `ClientClaimsPrefix`. Bản này xử lý client có `ClientDetails` liên kết trực tiếp với một partition. Các trường hợp cấp quyền chéo tổ chức, token tham chiếu, và resource indicator còn cần bổ sung. [Truy vấn 23.4](src/provider/client_grant.sql)

`Verifier::verify` phục vụ ba audience của Orchestrator. `Verifier::verify_access_token` phục vụ audience riêng của Resource Catalog. Bộ xác minh tái sử dụng khóa tối đa một giờ, tải lại khi gặp `kid` mới và giới hạn nhịp làm mới khi gặp nhiều khóa lạ. Bản triển khai áp dụng độ lệch đồng hồ 30 giây. [Bộ xác minh](src/lib.rs) · [Discovery và cache](src/discovery.rs)

Để introspect, API dùng tên đăng ký trong `identity.ApiResources` cùng shared secret còn hạn ở `identity.ApiResourceSecrets`. Identity xác minh chữ ký, `kid`, issuer, audience và thời điểm hiệu lực của access token RS256 do khóa đang cấu hình ký. Trường `scope` chỉ gồm các scope token và API cùng có. API sai thông tin xác thực nhận HTTP 401. Token hết hạn, token tham chiếu và token của audience khác nhận HTTP 200 với `{"active":false}`. Với token hợp lệ, `aud` là chuỗi cho một dịch vụ hoặc mảng cho nhiều dịch vụ, theo cách biểu diễn của Duende 6.1.5. [Truy vấn API](src/provider/api_resource.sql) · [Tạo payload của Duende](https://github.com/DuendeSoftware/products/blob/f0a2997f2d7ca8a83b7963c9f76e9c3c11c2c7c8/src/IdentityServer/Extensions/TokenExtensions.cs) · [Quy cách introspection](https://www.rfc-editor.org/rfc/rfc7662)

## Đối chiếu

Từ bản cài 23.4.0 trên máy, `UiPath.Orchestrator.dll` có các hàm `TryConfigureIdentityServerUserJwtAuthentication`, `TryConfigureIdentityServerS2SJwtAuthentication` và `TryConfigureOAuthJwtAuthentication`. Ba giá trị được đọc trực tiếp từ `UiPath.Orchestrator.dll.config`. Metadata CLR của `PartitionStatus` cho biết `Active=0`. Trong `Duende.IdentityServer.dll` đi kèm, phiên bản 6.1.5, `HashedSharedSecretValidator` gọi `Sha256`, `Sha512` và `FromBase64String`. Mã nguồn đúng commit ghi trong DLL xác nhận tên bảng `ApiResourceSecrets` và cách lọc scope của phản hồi introspection. [Bộ kiểm tra secret](https://github.com/DuendeSoftware/products/blob/f0a2997f2d7ca8a83b7963c9f76e9c3c11c2c7c8/src/IdentityServer/Validation/Default/HashedSharedSecretValidator.cs) · [Ánh xạ bảng](https://github.com/DuendeSoftware/products/blob/f0a2997f2d7ca8a83b7963c9f76e9c3c11c2c7c8/src/EntityFramework.Storage/Options/ConfigurationStoreOptions.cs) · [IntrospectionResponseGenerator](https://github.com/DuendeSoftware/products/blob/f0a2997f2d7ca8a83b7963c9f76e9c3c11c2c7c8/src/IdentityServer/ResponseHandling/Default/IntrospectionResponseGenerator.cs)

Discovery của lab gốc tại `https://localhost:18443/identity` công bố `/connect/token`, `/connect/introspect`, `/.well-known/openid-configuration/jwks`, hai phương thức client secret và khóa ký RS256. Hai yêu cầu `client_credentials` với cùng client thử nghiệm chưa đăng ký, qua Basic và qua form, đều nhận HTTP 400 và `{"error":"invalid_client"}`. Introspection trên bản gốc trả HTTP 401 với body rỗng cho hai ca thiếu thông tin xác thực và dùng đăng ký API giả. Luồng đăng ký và cấp scope cho ứng dụng bên ngoài dựa trên hướng dẫn UiPath. [UiPath Orchestrator 2023.4](https://docs.uipath.com/orchestrator/standalone/2023.4/api-guide/accessing-uipath-resources-using-external-applications) · [OIDC Discovery](https://openid.net/specs/openid-connect-discovery-1_0.html)

`cargo test -p orchestrator-identity` chạy các ca TLS, đổi khóa, phân biệt audience, kiểm tra chữ ký và ánh xạ danh tính tương ứng với bộ ca C#. Cả 21 ca của bộ C# tham chiếu đã chạy đạt trong .NET 10 SDK. Bài thử SQL xác minh cả SHA-256 và SHA-512, thử client bị vô hiệu hóa và secret hết hạn. Khóa ký được sinh lúc chạy. Seed yêu cầu database có tên và dấu sở hữu do `tests/sql_fixture.py` tạo. Đặt `UIPATH_RUST_IDENTITY_TEST_SQL` cho clone đã seed rồi chạy `cargo test -p orchestrator-identity -- --include-ignored`. [Seed SQL](tests/fixture_23_4.sql) · [Ca thử Rust](src/tests.rs) · [Ca thử C#](../../../identity-orchestrator-auth/Tests/BearerTests.cs)
