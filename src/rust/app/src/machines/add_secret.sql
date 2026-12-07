SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @machineKey nvarchar(36) = NULL, @machineName nvarchar(510) = NULL;
SELECT @machineKey = LOWER(CONVERT(nvarchar(36), [Key])), @machineName = Name
FROM dbo.Machines WITH (UPDLOCK, HOLDLOCK)
WHERE TenantId = @P1 AND IsDeleted = 0 AND LOWER(CONVERT(nvarchar(36), [Key])) = LOWER(@P2);

IF @machineKey IS NULL
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status, CAST(NULL AS int) AS id, CAST(NULL AS nvarchar(40)) AS created;
    RETURN;
END;

DECLARE @oauthId int = (SELECT Id FROM [identity].Clients WITH (UPDLOCK, HOLDLOCK) WHERE ClientId = @machineKey);
IF @oauthId IS NULL
BEGIN
    DECLARE @tenantKey nvarchar(100) = NULL, @accountId nvarchar(100) = NULL, @partitionId int = NULL;
    SELECT @tenantKey = [Key], @accountId = AccountId
    FROM dbo.Tenants
    WHERE Id = @P1 AND IsDeleted = 0;

    SELECT @partitionId = Id
    FROM [identity].Partitions
    WHERE GlobalId = TRY_CONVERT(uniqueidentifier, @tenantKey);

    IF @partitionId IS NULL
    BEGIN
        ROLLBACK TRANSACTION;
        SELECT CAST(2 AS int) AS status, CAST(NULL AS int) AS id, CAST(NULL AS nvarchar(40)) AS created;
        RETURN;
    END;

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
        @machineKey, 1, N'oidc', 1, @machineName, 0, 0,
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
END
ELSE
BEGIN
    UPDATE [identity].Clients
    SET Enabled = 1, Updated = SYSUTCDATETIME()
    WHERE Id = @oauthId;
    UPDATE [identity].ClientDetails
    SET IsDeleted = 0
    WHERE ClientId = @oauthId;
END;

DECLARE @created datetime2 = SYSUTCDATETIME();
INSERT [identity].ClientSecrets (ClientId, [Type], Value, Description, Created)
VALUES (@oauthId, N'SharedSecret', @P3, @P4, @created);
DECLARE @secId int = CONVERT(int, SCOPE_IDENTITY());

COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status, @secId AS id, CONVERT(nvarchar(40), @created, 127) + N'Z' AS created;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
