SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @processes uniqueidentifier, @libraries uniqueidentifier;

SELECT @processes = Id FROM dbo.PackageFeeds WITH (UPDLOCK, HOLDLOCK)
WHERE TenantId=@P1 AND Purpose=1 AND IsDeleted=0;

IF @processes IS NULL
BEGIN
    SET @processes = NEWID();
    INSERT dbo.PackageFeeds (
        Id, TenantId, Name, NormalizedName, Purpose, IsPublic,
        AuthenticationType, AllowPackageOverwrites, AllowPackageDeletion,
        IsExternal, ApiKey, IsDeleted
    )
    VALUES (
        @processes, @P1, N'Processes', N'PROCESSES', 1, 0,
        0, 0, 1,
        0, LOWER(CONVERT(nvarchar(36), NEWID())), 0
    );
END;

SELECT @libraries = Id FROM dbo.PackageFeeds WITH (UPDLOCK, HOLDLOCK)
WHERE TenantId=@P1 AND Purpose=2 AND IsDeleted=0;

IF @libraries IS NULL
BEGIN
    SET @libraries = NEWID();
    INSERT dbo.PackageFeeds (
        Id, TenantId, Name, NormalizedName, Purpose, IsPublic,
        AuthenticationType, AllowPackageOverwrites, AllowPackageDeletion,
        IsExternal, ApiKey, IsDeleted
    )
    VALUES (
        @libraries, @P1, N'Libraries', N'LIBRARIES', 2, 0,
        0, 0, 1,
        0, LOWER(CONVERT(nvarchar(36), NEWID())), 0
    );
END;

COMMIT TRANSACTION;
SELECT LOWER(CONVERT(nvarchar(36), @processes)) AS ProcessesFeedId,
       LOWER(CONVERT(nvarchar(36), @libraries)) AS LibrariesFeedId;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
