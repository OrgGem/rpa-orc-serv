SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();
DECLARE @key uniqueidentifier = NEWID();
DECLARE @license nvarchar(510) = ISNULL(NULLIF(@P3, N''), LOWER(CONVERT(nvarchar(36), NEWID())));
IF EXISTS (SELECT 1 FROM dbo.Machines WITH (UPDLOCK, HOLDLOCK) WHERE TenantId=@P1 AND Name=@P2 AND IsDeleted=0)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status, CAST(NULL AS bigint) AS id;
    RETURN;
END;
IF EXISTS (SELECT 1 FROM dbo.Machines WITH (UPDLOCK, HOLDLOCK) WHERE LicenseKey=@license AND IsDeleted=0)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(2 AS int) AS status, CAST(NULL AS bigint) AS id;
    RETURN;
END;
INSERT dbo.Machines (
    TenantId, LicenseKey, Name, Description,
    NonProductionSlots, UnattendedSlots, HeadlessSlots, TestAutomationSlots,
    DevelopmentSlots, AutomationCloudSlots, AutomationCloudTestAutomationSlots,
    Type, Scope, AutomationType, TargetFramework,
    [Key], IsDeleted, CreationTime
)
VALUES (
    @P1, @license, @P2, @P4,
    @P5, @P6, @P7, @P8,
    0, 0, 0,
    @P9, @P10, @P11, @P12,
    @key, 0, @now
);
DECLARE @id bigint = CONVERT(bigint, SCOPE_IDENTITY());
INSERT dbo.MachineVersions (TenantId, LicenseKey, IsActive, MachineId, IsDeleted, CreationTime)
VALUES (@P1, @license, 1, @id, 0, @now);

DECLARE @tenantKey nvarchar(100) = NULL, @accountId nvarchar(100) = NULL, @partitionId int = NULL;
SELECT @tenantKey = [Key], @accountId = AccountId
FROM dbo.Tenants
WHERE Id = @P1 AND IsDeleted = 0;

SELECT @partitionId = Id
FROM [identity].Partitions
WHERE GlobalId = TRY_CONVERT(uniqueidentifier, @tenantKey);

IF @partitionId IS NOT NULL AND NULLIF(@P13, N'') IS NOT NULL
BEGIN
    DECLARE @clientId nvarchar(200) = LOWER(CONVERT(nvarchar(36), @key));
    DECLARE @oauthId int = NULL;
    INSERT [identity].Clients (
        ClientId, Enabled, ProtocolType, RequireClientSecret, ClientName, RequireConsent, AllowRememberConsent,
        AlwaysIncludeUserClaimsInIdToken, RequirePkce, AllowPlainTextPkce, AllowAccessTokensViaBrowser,
        FrontChannelLogoutSessionRequired, BackChannelLogoutSessionRequired, AllowOfflineAccess,
        IdentityTokenLifetime, AccessTokenLifetime, AuthorizationCodeLifetime, AbsoluteRefreshTokenLifetime,
        SlidingRefreshTokenLifetime, RefreshTokenUsage, UpdateAccessTokenClaimsOnRefresh, RefreshTokenExpiration,
        AccessTokenType, EnableLocalLogin, IncludeJwtId, AlwaysSendClientClaims, ClientClaimsPrefix, Created,
        DeviceCodeLifetime, NonEditable
    )
    VALUES (
        @clientId, 1, N'oidc', 1, @P2, 0, 0,
        0, 0, 0, 0,
        0, 0, 0,
        300, 3600, 300, 0,
        0, 0, 0, 0,
        0, 0, 1, 1, NULL, SYSUTCDATETIME(),
        300, 0
    );
    SET @oauthId = CONVERT(int, SCOPE_IDENTITY());

    INSERT [identity].ClientDetails (ClientId, PartitionId, IsDeleted, TemplateType)
    VALUES (@oauthId, @partitionId, 0, 0);

    INSERT [identity].ClientClaims (ClientId, [Type], Value)
    VALUES (@oauthId, N'client_template_type', N'0');

    IF NULLIF(@accountId, N'') IS NOT NULL
        INSERT [identity].ClientClaims (ClientId, [Type], Value)
        VALUES (@oauthId, N'account_id', @accountId);

    INSERT [identity].ClientGrantTypes (ClientId, GrantType)
    VALUES (@oauthId, N'client_credentials');

    IF NOT EXISTS (SELECT 1 FROM [identity].ApiResources WHERE Name = N'UiPath.Orchestrator')
        INSERT [identity].ApiResources (Enabled, Name, Created, NonEditable, ShowInDiscoveryDocument)
        VALUES (1, N'UiPath.Orchestrator', SYSUTCDATETIME(), 0, 1);

    DECLARE @apiResId int = (SELECT TOP 1 Id FROM [identity].ApiResources WHERE Name = N'UiPath.Orchestrator');
    DECLARE @mScopes TABLE (Scope nvarchar(200));
    INSERT @mScopes VALUES
        (N'OR.Robots.Read'),
        (N'OR.Execution.Read'),
        (N'OR.Queues.Read'),
        (N'OR.Queues.Write'),
        (N'OR.Assets.Read'),
        (N'OR.Assets.Write'),
        (N'OR.Monitoring.Write');

    INSERT [identity].ApiScopes (Name, Required, Emphasize, ShowInDiscoveryDocument, Enabled)
    SELECT DISTINCT s.Scope, 0, 0, 1, 1
    FROM @mScopes s
    WHERE NOT EXISTS (SELECT 1 FROM [identity].ApiScopes a WHERE a.Name = s.Scope);

    IF @apiResId IS NOT NULL
        INSERT [identity].ApiResourceScopes (Scope, ApiResourceId)
        SELECT DISTINCT s.Scope, @apiResId
        FROM @mScopes s
        WHERE NOT EXISTS (
            SELECT 1 FROM [identity].ApiResourceScopes ars
            WHERE ars.ApiResourceId = @apiResId AND ars.Scope = s.Scope
        );

    INSERT [identity].ClientScopes (ClientId, Scope)
    SELECT @oauthId, s.Scope
    FROM @mScopes s;

    INSERT [identity].ClientSecrets (ClientId, [Type], Value, Description, Created)
    VALUES (@oauthId, N'SharedSecret', @P13, @P14, SYSUTCDATETIME());
END;

COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status, @id AS id;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
