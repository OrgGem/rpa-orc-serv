-- Disposable registrations for the Rust port's marked schema-clone tests.
SET XACT_ABORT ON;
SET ANSI_NULLS ON;
SET ANSI_WARNINGS ON;
SET ANSI_PADDING ON;
SET ARITHABORT ON;
SET CONCAT_NULL_YIELDS_NULL ON;
SET QUOTED_IDENTIFIER ON;
SET NUMERIC_ROUNDABORT OFF;
IF DB_NAME() NOT LIKE N'Rust234Test[_]%' OR NOT EXISTS (
    SELECT 1 FROM sys.extended_properties WHERE class = 0 AND name = N'RustPortTestOwner'
) THROW 50000, 'This fixture requires a marked Rust port test database.', 1;

BEGIN TRANSACTION;
DECLARE @partitionKey uniqueidentifier = '00000000-0000-4000-8000-000000000011';
DECLARE @accountKey nvarchar(36) = N'00000000-0000-4000-8000-000000000012';
IF NOT EXISTS (SELECT 1 FROM [identity].Partitions WHERE GlobalId = @partitionKey)
    INSERT INTO [identity].Partitions ([Type], GlobalId, [Status], Name) VALUES (1, @partitionKey, 0, N'RustPortTest');
DECLARE @partitionId int = (SELECT Id FROM [identity].Partitions WHERE GlobalId = @partitionKey);
DECLARE @registrations TABLE (ClientId nvarchar(200), SecretHash nvarchar(100), Enabled bit, Expiration datetime2);
INSERT @registrations VALUES
    (N'port-test', N'rw+VF28P6p+DNb6vti1BUyE68zeR6Z5gBWh0JJOFgTs=', 1, NULL),
    (N'port-catalog-publisher', N'8kOX3vulQWN+JqQRxXMSLS6+eUbWoxkmFkW01BwVWGI=', 1, NULL),
    (N'port-test-expired', N'rw+VF28P6p+DNb6vti1BUyE68zeR6Z5gBWh0JJOFgTs=', 1, '20000101'),
    (N'port-test-disabled', N'rw+VF28P6p+DNb6vti1BUyE68zeR6Z5gBWh0JJOFgTs=', 0, NULL),
    (N'port-sha512', N'75bz66rHeTdhcMbHjZyc7idMYya+WUAQHuqfv2i/sQVEhVV6sn2ySBo1ldx20XjSVtgRceXoisJ8jYGW3Ke04Q==', 1, NULL);
DECLARE @grants TABLE (ClientId nvarchar(200), Scope nvarchar(200), Audience nvarchar(200));
INSERT @grants VALUES
    (N'port-test', N'OR.Jobs.Read', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Jobs.Write', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Monitoring.Read', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Execution.Read', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Queues.Read', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Queues.Write', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Assets.Read', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Assets.Write', N'UiPath.Orchestrator'),
    (N'port-test', N'RCS.FolderAuthorization', N'catalog'),
    (N'port-test-expired', N'OR.Jobs.Read', N'UiPath.Orchestrator'),
    (N'port-test-disabled', N'OR.Jobs.Read', N'UiPath.Orchestrator'),
    (N'port-sha512', N'OR.Jobs.Read', N'UiPath.Orchestrator'),
    (N'port-catalog-publisher', N'MB.Subscriber.ResourceCatalog', N'catalog-s2s');

INSERT [identity].Clients (
    ClientId, Enabled, ProtocolType, RequireClientSecret, RequireConsent, AllowRememberConsent,
    AlwaysIncludeUserClaimsInIdToken, RequirePkce, AllowPlainTextPkce, AllowAccessTokensViaBrowser,
    FrontChannelLogoutSessionRequired, BackChannelLogoutSessionRequired, AllowOfflineAccess,
    IdentityTokenLifetime, AccessTokenLifetime, AuthorizationCodeLifetime, AbsoluteRefreshTokenLifetime,
    SlidingRefreshTokenLifetime, RefreshTokenUsage, UpdateAccessTokenClaimsOnRefresh, RefreshTokenExpiration,
    AccessTokenType, EnableLocalLogin, IncludeJwtId, AlwaysSendClientClaims, ClientClaimsPrefix, Created, DeviceCodeLifetime, NonEditable
) SELECT r.ClientId, r.Enabled, N'oidc', 1, 0, 0, 0, 1, 0, 0, 0, 0, 0,
         300, 600, 300, 0, 0, 0, 0, 0, 0, 0, 1, 1, NULL, SYSUTCDATETIME(), 300, 0
  FROM @registrations r WHERE NOT EXISTS (SELECT 1 FROM [identity].Clients c WHERE c.ClientId = r.ClientId);
INSERT [identity].ClientDetails (ClientId, PartitionId, IsDeleted)
SELECT c.Id, @partitionId, 0 FROM @registrations r JOIN [identity].Clients c ON c.ClientId = r.ClientId
WHERE NOT EXISTS (SELECT 1 FROM [identity].ClientDetails d WHERE d.ClientId = c.Id);
INSERT [identity].ClientClaims (ClientId, [Type], Value)
SELECT c.Id, N'account_id', @accountKey FROM @registrations r JOIN [identity].Clients c ON c.ClientId = r.ClientId
WHERE NOT EXISTS (SELECT 1 FROM [identity].ClientClaims cc WHERE cc.ClientId = c.Id AND cc.[Type] = N'account_id');
INSERT [identity].ClientSecrets (ClientId, [Type], Value, Created, Expiration)
SELECT c.Id, N'SharedSecret', r.SecretHash, SYSUTCDATETIME(), r.Expiration FROM @registrations r JOIN [identity].Clients c ON c.ClientId = r.ClientId
WHERE NOT EXISTS (SELECT 1 FROM [identity].ClientSecrets s WHERE s.ClientId = c.Id AND s.Value = r.SecretHash);
INSERT [identity].ClientGrantTypes (ClientId, GrantType)
SELECT c.Id, N'client_credentials' FROM @registrations r JOIN [identity].Clients c ON c.ClientId = r.ClientId
WHERE NOT EXISTS (SELECT 1 FROM [identity].ClientGrantTypes g WHERE g.ClientId = c.Id AND g.GrantType = N'client_credentials');
INSERT [identity].ApiResources (Enabled, Name, Created, NonEditable, ShowInDiscoveryDocument)
SELECT DISTINCT 1, g.Audience, SYSUTCDATETIME(), 0, 1 FROM @grants g
WHERE NOT EXISTS (SELECT 1 FROM [identity].ApiResources r WHERE r.Name = g.Audience);
DECLARE @apiSecrets TABLE (Name nvarchar(200), SecretHash nvarchar(100), Expiration datetime2);
INSERT @apiSecrets VALUES
    (N'UiPath.Orchestrator', N'jSqzP/KiHy0OU4+1B4VrMbGYU5KS1xqqQlfs6fJPbYw=', NULL),
    (N'catalog', N'MHMTpoT2i8sK1A3NXGpZU3oVg1E4K2N/JCS/Yv6PTKZ7HcrQOcQp1vWegdmb22ckrfCJzxAKAl6IR1yC80w/Pg==', NULL),
    (N'UiPath.Orchestrator', N'NuWNRrEANFysokryfwG2gvD3UZ5sNV9KPFoP0PSIqms=', '20000101');
INSERT [identity].ApiResourceSecrets (ApiResourceId, [Type], Value, Created, Expiration)
SELECT r.Id, N'SharedSecret', t.SecretHash, SYSUTCDATETIME(), t.Expiration
FROM @apiSecrets t JOIN [identity].ApiResources r ON r.Name = t.Name
WHERE NOT EXISTS (SELECT 1 FROM [identity].ApiResourceSecrets s WHERE s.ApiResourceId = r.Id AND s.Value = t.SecretHash);
INSERT [identity].ApiScopes (Name, Required, Emphasize, ShowInDiscoveryDocument, Enabled)
SELECT DISTINCT g.Scope, 0, 0, 1, 1 FROM @grants g WHERE NOT EXISTS (SELECT 1 FROM [identity].ApiScopes s WHERE s.Name = g.Scope);
INSERT [identity].ApiResourceScopes (Scope, ApiResourceId)
SELECT DISTINCT g.Scope, r.Id FROM @grants g JOIN [identity].ApiResources r ON r.Name = g.Audience
WHERE NOT EXISTS (SELECT 1 FROM [identity].ApiResourceScopes s WHERE s.ApiResourceId = r.Id AND s.Scope = g.Scope);
INSERT [identity].ClientScopes (Scope, ClientId)
SELECT g.Scope, c.Id FROM @grants g JOIN [identity].Clients c ON c.ClientId = g.ClientId
WHERE NOT EXISTS (SELECT 1 FROM [identity].ClientScopes s WHERE s.ClientId = c.Id AND s.Scope = g.Scope);
COMMIT TRANSACTION;
