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
    (N'port-test', N'OR.Execution.Write', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Monitoring.Write', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Queues.Read', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Queues.Write', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Assets.Read', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Assets.Write', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Machines.Read', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Machines.Write', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Robots.Read', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Robots.Write', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Folders.Read', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Folders.Write', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Users.Read', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Users.Write', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Settings.Read', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Settings.Write', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Administration.Read', N'UiPath.Orchestrator'),
    (N'port-test', N'OR.Administration.Write', N'UiPath.Orchestrator'),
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
IF NOT EXISTS (SELECT 1 FROM [identity].ApiResources WHERE Name = N'OrchestratorApiUserAccess')
    INSERT [identity].ApiResources (Enabled, Name, Created, NonEditable, ShowInDiscoveryDocument)
    VALUES (1, N'OrchestratorApiUserAccess', SYSUTCDATETIME(), 0, 1);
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
IF NOT EXISTS (SELECT 1 FROM [identity].ApiScopes WHERE Name = N'OrchestratorApiUserAccess')
    INSERT [identity].ApiScopes (Name, Required, Emphasize, ShowInDiscoveryDocument, Enabled)
    VALUES (N'OrchestratorApiUserAccess', 0, 0, 1, 1);
INSERT [identity].ApiResourceScopes (Scope, ApiResourceId)
SELECT DISTINCT g.Scope, r.Id FROM @grants g JOIN [identity].ApiResources r ON r.Name = g.Audience
WHERE NOT EXISTS (SELECT 1 FROM [identity].ApiResourceScopes s WHERE s.ApiResourceId = r.Id AND s.Scope = g.Scope);
INSERT [identity].ApiResourceScopes (Scope, ApiResourceId)
SELECT N'OrchestratorApiUserAccess', r.Id FROM [identity].ApiResources r
WHERE r.Name = N'OrchestratorApiUserAccess'
  AND NOT EXISTS (SELECT 1 FROM [identity].ApiResourceScopes s WHERE s.ApiResourceId = r.Id AND s.Scope = N'OrchestratorApiUserAccess');
INSERT [identity].ClientScopes (Scope, ClientId)
SELECT g.Scope, c.Id FROM @grants g JOIN [identity].Clients c ON c.ClientId = g.ClientId
WHERE NOT EXISTS (SELECT 1 FROM [identity].ClientScopes s WHERE s.ClientId = c.Id AND s.Scope = g.Scope);

-- Ensure 23.4 Orchestrator.PKCEOpenId and Orchestrator.Ropc interactive clients + IdentityResources + port-admin user exist
DECLARE @pkceClientId nvarchar(200) = N'744bb958-ae15-4d8d-8a0a-9d480d73e00d';
DECLARE @ropcClientId nvarchar(200) = N'4d7f2bf2-9093-4959-9d52-b4a660f1485f';
DECLARE @idRes TABLE (Name nvarchar(200));
INSERT @idRes VALUES (N'openid'), (N'profile'), (N'email'), (N'tenant');
INSERT [identity].IdentityResources (Enabled, Name, Required, Emphasize, ShowInDiscoveryDocument, Created, NonEditable)
SELECT 1, r.Name, CASE WHEN r.Name=N'openid' THEN 1 ELSE 0 END, 0, 1, SYSUTCDATETIME(), 0
FROM @idRes r WHERE NOT EXISTS (SELECT 1 FROM [identity].IdentityResources ir WHERE ir.Name = r.Name);

IF NOT EXISTS (SELECT 1 FROM [identity].Clients WHERE ClientId = @pkceClientId)
    INSERT [identity].Clients (
        ClientId, ClientName, Enabled, ProtocolType, RequireClientSecret, RequireConsent, AllowRememberConsent,
        AlwaysIncludeUserClaimsInIdToken, RequirePkce, AllowPlainTextPkce, AllowAccessTokensViaBrowser,
        FrontChannelLogoutSessionRequired, BackChannelLogoutSessionRequired, AllowOfflineAccess,
        IdentityTokenLifetime, AccessTokenLifetime, AuthorizationCodeLifetime, AbsoluteRefreshTokenLifetime,
        SlidingRefreshTokenLifetime, RefreshTokenUsage, UpdateAccessTokenClaimsOnRefresh, RefreshTokenExpiration,
        AccessTokenType, EnableLocalLogin, IncludeJwtId, AlwaysSendClientClaims, ClientClaimsPrefix, Created, DeviceCodeLifetime, NonEditable
    ) VALUES (
        @pkceClientId, N'Orchestrator.PKCEOpenId', 1, N'oidc', 0, 0, 0,
        0, 1, 0, 0,
        0, 0, 1,
        300, 3600, 300, 2592000,
        1296000, 1, 1, 1,
        0, 1, 1, 0, NULL, SYSUTCDATETIME(), 300, 0
    );
ELSE
    UPDATE [identity].Clients SET Enabled = 1, RequireClientSecret = 0, RequirePkce = 1, AllowOfflineAccess = 1, AccessTokenType = 0
    WHERE ClientId = @pkceClientId;

IF NOT EXISTS (SELECT 1 FROM [identity].Clients WHERE ClientId = @ropcClientId)
    INSERT [identity].Clients (
        ClientId, ClientName, Enabled, ProtocolType, RequireClientSecret, RequireConsent, AllowRememberConsent,
        AlwaysIncludeUserClaimsInIdToken, RequirePkce, AllowPlainTextPkce, AllowAccessTokensViaBrowser,
        FrontChannelLogoutSessionRequired, BackChannelLogoutSessionRequired, AllowOfflineAccess,
        IdentityTokenLifetime, AccessTokenLifetime, AuthorizationCodeLifetime, AbsoluteRefreshTokenLifetime,
        SlidingRefreshTokenLifetime, RefreshTokenUsage, UpdateAccessTokenClaimsOnRefresh, RefreshTokenExpiration,
        AccessTokenType, EnableLocalLogin, IncludeJwtId, AlwaysSendClientClaims, ClientClaimsPrefix, Created, DeviceCodeLifetime, NonEditable
    ) VALUES (
        @ropcClientId, N'Orchestrator.Ropc', 1, N'oidc', 0, 0, 0,
        0, 0, 0, 0,
        0, 0, 1,
        300, 3600, 300, 2592000,
        1296000, 1, 1, 1,
        0, 1, 1, 0, NULL, SYSUTCDATETIME(), 300, 0
    );
ELSE
    UPDATE [identity].Clients SET Enabled = 1, RequireClientSecret = 0, AccessTokenType = 0 WHERE ClientId = @ropcClientId;

INSERT [identity].ClientGrantTypes (ClientId, GrantType)
SELECT c.Id, gt.GrantType FROM [identity].Clients c
CROSS JOIN (VALUES (N'authorization_code'), (N'refresh_token')) gt(GrantType)
WHERE c.ClientId = @pkceClientId
  AND NOT EXISTS (SELECT 1 FROM [identity].ClientGrantTypes g WHERE g.ClientId = c.Id AND g.GrantType = gt.GrantType);

INSERT [identity].ClientGrantTypes (ClientId, GrantType)
SELECT c.Id, N'password' FROM [identity].Clients c
WHERE c.ClientId = @ropcClientId
  AND NOT EXISTS (SELECT 1 FROM [identity].ClientGrantTypes g WHERE g.ClientId = c.Id AND g.GrantType = N'password');

INSERT [identity].ClientScopes (Scope, ClientId)
SELECT sc.Scope, c.Id FROM [identity].Clients c
CROSS JOIN (VALUES (N'openid'), (N'profile'), (N'email'), (N'offline_access'), (N'tenant'), (N'OrchestratorApiUserAccess'), (N'RCS.FolderAuthorization')) sc(Scope)
WHERE c.ClientId IN (@pkceClientId, @ropcClientId)
  AND NOT EXISTS (SELECT 1 FROM [identity].ClientScopes cs WHERE cs.ClientId = c.Id AND cs.Scope = sc.Scope);

DECLARE @portAdminId uniqueidentifier = '420b6c7e-99d3-47cf-927a-38e2f9782816';
IF NOT EXISTS (SELECT 1 FROM [identity].AspNetUsers WHERE Id = @portAdminId)
    INSERT [identity].AspNetUsers (
        Id, UserName, NormalizedUserName, Email, NormalizedEmail, EmailConfirmed, PasswordHash,
        SecurityStamp, ConcurrencyStamp, PhoneNumberConfirmed, TwoFactorEnabled, LockoutEnabled,
        AccessFailedCount, MasterPartitionId, [Type], IsDeleted, IsFirstLogin, IsActive,
        Name, Surname, CreationTime, DisplayName
    ) VALUES (
        @portAdminId, N'port-admin', N'PORT-ADMIN', N'port-admin@example.test', N'PORT-ADMIN@EXAMPLE.TEST', 1,
        N'AQAAAAEAACcQAAAAEDAxMjM0NTY3ODlhYmNkZWZyLhNH3xwTkHaNRtuQsUjEAEPjl54yioR/H9QybN/VAQ==',
        CONVERT(nvarchar(36), NEWID()), CONVERT(nvarchar(36), NEWID()), 0, 0, 0,
        0, @partitionId, 0, 0, 0, 1,
        N'Port', N'Admin', SYSUTCDATETIME(), N'Port Admin'
    );
IF NOT EXISTS (SELECT 1 FROM [identity].UserPartitions WHERE UserId = @portAdminId AND PartitionId = @partitionId)
    INSERT [identity].UserPartitions (UserId, PartitionId, CreationTime) VALUES (@portAdminId, @partitionId, SYSUTCDATETIME());
COMMIT TRANSACTION;
