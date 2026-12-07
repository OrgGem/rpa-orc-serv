SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();
DECLARE @feedId uniqueidentifier, @processKey nvarchar(max), @currentVer nvarchar(100);

SELECT @feedId = r.FeedId,
       @processKey = r.ProcessKey,
       @currentVer = rv.VersionNumber
FROM dbo.Releases r WITH (UPDLOCK, HOLDLOCK)
OUTER APPLY (
    SELECT TOP (1) VersionNumber FROM dbo.ReleaseVersions v
    WHERE v.ReleaseId=r.Id AND v.IsDeleted=0
    ORDER BY v.CreationTime DESC, v.Id DESC
) rv
WHERE r.TenantId=@P1 AND r.OrganizationUnitId=@P2 AND r.Id=@P3 AND r.IsDeleted=0;

IF @processKey IS NULL
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status;
    RETURN;
END;

DECLARE @targetVer nvarchar(100) = NULL;
DECLARE @normId nvarchar(256) = LOWER(@processKey);

IF @P4 = 1 -- UpdateToSpecificPackageVersion
BEGIN
    DECLARE @normSpecific nvarchar(128) = LOWER(@P5);
    SELECT TOP (1) @targetVer = pd.Version
    FROM dbo.PackageDefinitions pd
    WHERE (@feedId IS NULL OR pd.FeedId=@feedId)
      AND pd.NormalizedId=@normId AND pd.NormalizedVersion=@normSpecific AND pd.IsDeleted=0
    ORDER BY pd.Id DESC;
    IF @targetVer IS NULL
    BEGIN
        ROLLBACK TRANSACTION;
        SELECT CAST(2 AS int) AS status;
        RETURN;
    END;
END
ELSE IF @P4 = 2 -- UpdateToLatestPackageVersion
BEGIN
    SELECT TOP (1) @targetVer = pd.Version
    FROM dbo.PackageDefinitions pd
    WHERE (@feedId IS NULL OR pd.FeedId=@feedId)
      AND pd.NormalizedId=@normId AND pd.IsDeleted=0 AND pd.IsPrerelease=0
    ORDER BY pd.ComparableVersion DESC, pd.Id DESC;
    IF @targetVer IS NULL
    BEGIN
        ROLLBACK TRANSACTION;
        SELECT CAST(2 AS int) AS status;
        RETURN;
    END;
END
ELSE IF @P4 = 3 -- RollbackToPreviousReleaseVersion
BEGIN
    SELECT TOP (1) @targetVer = rv.VersionNumber
    FROM dbo.ReleaseVersions rv
    WHERE rv.ReleaseId=@P3 AND rv.IsDeleted=0 AND rv.VersionNumber <> ISNULL(@currentVer, N'')
    ORDER BY rv.CreationTime DESC, rv.Id DESC;
    IF @targetVer IS NULL
    BEGIN
        ROLLBACK TRANSACTION;
        SELECT CAST(3 AS int) AS status;
        RETURN;
    END;
END;

IF @targetVer IS NOT NULL AND @targetVer <> ISNULL(@currentVer, N'')
BEGIN
    DECLARE @metaId bigint = NULL, @epId bigint = NULL, @tf int = NULL, @reqUi bit = NULL, @multiEp bit = NULL;
    SELECT TOP (1)
           @metaId = pm.Id,
           @tf = pm.TargetFramework,
           @reqUi = pm.RequiresUserInteraction,
           @multiEp = pm.SupportsMultipleEntryPoints
    FROM dbo.PackageMetadata pm
    WHERE (@feedId IS NULL OR pm.FeedId=@feedId)
      AND LOWER(pm.Identifier)=@normId AND LOWER(pm.Version)=LOWER(@targetVer) AND pm.IsDeleted=0
    ORDER BY pm.Id DESC;

    IF @metaId IS NOT NULL
    BEGIN
        SELECT TOP (1) @epId = ep.Id
        FROM dbo.PackageEntryPoints ep
        WHERE ep.PackageMetadataId=@metaId
        ORDER BY ep.Id ASC;
    END;

    INSERT dbo.ReleaseVersions (ReleaseId, VersionNumber, IsDeleted, CreationTime, PackageMetadataId)
    VALUES (@P3, @targetVer, 0, @now, @metaId);

    UPDATE dbo.Releases
    SET EntryPointId = COALESCE(@epId, EntryPointId),
        TargetFramework = COALESCE(@tf, TargetFramework),
        RequiresUserInteraction = COALESCE(@reqUi, RequiresUserInteraction),
        SupportsMultipleEntryPoints = COALESCE(@multiEp, SupportsMultipleEntryPoints),
        LastModificationTime = @now
    WHERE Id=@P3;
END;

COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
