# Queue transactions in Orchestrator 23.4

The native service resolves queue names through the active `dbo.QueueOrganizationUnits` link in the authenticated folder. Transactions belong to the queue definition. A user with the required grants in another linked folder can read the same queue items. Removing its link removes that folder's access to them.

| HTTP operation | Accepted OAuth scope | Required permissions in the selected folder |
| --- | --- | --- |
| `POST /odata/Queues/UiPathODataSvc.AddQueueItem` | `OR.Queues` or `OR.Queues.Write` | `Queues.View` and `Transactions.Create` |
| `GET /odata/QueueItems` and `GET /odata/QueueItems({key})` | `OR.Queues` or `OR.Queues.Read` | `Queues.View` and `Transactions.View` |
| `GET /odata/QueueDefinitions` and `GET /odata/QueueDefinitions({key})` | `OR.Queues` or `OR.Queues.Read` | `Queues.View` |

The collection supports paging, counts and selecting scalar/complex fields. Use a single equality filter on `Id`, `QueueDefinitionId` or `Reference` for transactions and on `Id` or `Name` for definitions. The OData entity key is the numeric SQL ID. A successful enqueue returns HTTP 201 with the transaction and its `Location` header.

```json
{
  "itemData": {
    "Name": "RustNativeQueue",
    "Priority": "Normal",
    "Reference": "invoice-456",
    "SpecificContent": {"invoice": 456, "source": "intake"}
  }
}
```

## Assembly and database evidence

The local 23.4 installation exposes Swagger API v16. `QueuesController.AddQueueItem` calls `QueueItemsService.CreateNextItem`. Its 23.4 `CreateQueueItemAsync` allocates a queue-item key, trims the reference, applies supplied dates and serializes the specific content. The initial statuses are `New` and `None`. Omitted priority resolves to `High`. The input DTO includes `Progress`, which this admission operation leaves unset. When `SlaInMinutes` is nonzero the service sets priority to `High` and derives a missing deadline from the current UTC time. A positive risk SLA supplies a missing risk date. Explicit dates take precedence.

`QueueItemDataDtoValidator` rejects a colon, a period or an at sign in a top-level content key. A reference can contain up to 128 UTF-16 code units. The configured size check rejects serialized content when its UTF-16 byte length reaches `Queue.MaxSpecificDataSizeInKiloBytes` times 1024. The native `queue_max_specific_data_kib` setting has the original default of 1024. `SqlDateRangeAttribute` accepts dates from 1753-01-01 through 9999-12-31 23:59:59 UTC. SQL Server stores dates with its original `datetime` precision.

The HTTP handler authenticates the caller before reading the JSON body. It allows three wire bytes per configured UTF-16 byte, plus 64 KiB for the envelope, since an ASCII JSON Unicode escape can represent a two-byte UTF-16 code unit with six bytes on the wire. The resulting request cap ranges from 2 MiB to the 300 MiB IIS limit in the installed `Web.config`. The queue-specific data limit applies after JSON decoding.

`QueueItemsManager.CreateAsync` calls `QueueUniqueReferenceManager.HandleInsertAsync` for a definition with `EnforceUniqueReference` and records a creation event through `QueueItemEventsManager.CreateFromItemAsync`. The native service writes `dbo.QueueItemUniqueReferences`, `dbo.QueueItems` and `dbo.QueueItemEvents` within one transaction. The original unique index enforces the tenant, definition and reference combination under SQL Server's collation. Missing references return 400/1850, duplicates 409/1016 and unknown queues 404/1002. The item retains its definition's originating folder and its event records the calling folder and actor.

`QueueItemsRepository.GetAllInFolders` uses the definition's folder links. The native read paths apply tenant and folder predicates before counts, paging or projections. They expose cleartext payloads for unencrypted data. Encrypted definitions or items expose metadata and return null for payloads, progress and exception detail.

## Runtime boundaries

Admission covers queues with an originating folder, including shared queues, optional or unique references and SLA dates. A queue requiring input-schema validation or encryption receives HTTP 501. An enabled queue-driven process schedule or tenant webhook subscribed to `queueItem.added` also yields 501. These checks run before admission writes. Robot transaction processing, retries, bulk admission, SignalR notifications, Insights and `$expand` remain outside these five HTTP operations. The JSON fields preserve their values and property order. Raw JSON formatting of floating-point values can differ between JSON.NET and Rust.

## Verification

Run `pwsh -NoProfile -File app/src/queues/reference.ps1` from `src/rust` on a machine with the 23.4 installation. This process instantiates the installed DTOs and validator with synthetic values and checks their serialization, validation errors, date range and enum values.

The guarded `seed-23.4.sql` supplies a queue in the marked, schema-only SQL test database. Load the shared tenant/folder and permission fixtures first. With `ORCHESTRATOR_TEST_SQL` pointing to that database, run `cargo test -p uipath-orchestrator queues::tests -- --include-ignored`. The tests exercise the genuine registry and audit tables, simultaneous reference admission, visibility in linked and unlinked folders, tenant isolation, SLA dates, encrypted payload redaction and the unsupported admission response.
