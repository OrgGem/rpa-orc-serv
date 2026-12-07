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

IF @P4 IS NOT NULL AND EXISTS (
    SELECT 1 FROM dbo.Releases WITH (UPDLOCK, HOLDLOCK)
    WHERE TenantId=@P1 AND OrganizationUnitId=@P2 AND Name=@P4 AND Id<>@P3 AND IsDeleted=0
)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(2 AS int) AS status;
    RETURN;
END;

DECLARE @newMetaId bigint = NULL, @newEpId bigint = NULL;
IF @P5 IS NOT NULL AND @P5 <> ISNULL(@currentVer, N'')
BEGIN
    DECLARE @normId nvarchar(256) = LOWER(@processKey);
    DECLARE @normVer nvarchar(128) = LOWER(@P5);
    IF NOT EXISTS (
        SELECT 1 FROM dbo.PackageDefinitions WITH (HOLDLOCK)
        WHERE (@feedId IS NULL OR FeedId=@feedId)
          AND NormalizedId=@normId AND NormalizedVersion=@normVer AND IsDeleted=0
    )
    BEGIN
        ROLLBACK TRANSACTION;
        SELECT CAST(3 AS int) AS status;
        RETURN;
    END;
    SELECT TOP (1) @newMetaId = pm.Id
    FROM dbo.PackageMetadata pm
    WHERE (@feedId IS NULL OR pm.FeedId=@feedId)
      AND LOWER(pm.Identifier)=@normId AND LOWER(pm.Version)=@normVer AND pm.IsDeleted=0
    ORDER BY pm.Id DESC;
    IF @newMetaId IS NOT NULL
    BEGIN
        SELECT TOP (1) @newEpId = ep.Id
        FROM dbo.PackageEntryPoints ep
        WHERE ep.PackageMetadataId=@newMetaId
        ORDER BY ep.Id ASC;
    END;
    INSERT dbo.ReleaseVersions (ReleaseId, VersionNumber, IsDeleted, CreationTime, PackageMetadataId)
    VALUES (@P3, @P5, 0, @now, @newMetaId);
END;

UPDATE dbo.Releases
SET Name = COALESCE(@P4, Name),
    Description = CASE WHEN @P11 = 1 THEN @P6 ELSE Description END,
    InputArguments = CASE WHEN @P12 = 1 THEN @P7 ELSE InputArguments END,
    AutoUpdate = COALESCE(@P8, AutoUpdate),
    JobPriority = COALESCE(@P9, JobPriority),
    SpecificPriorityValue = COALESCE(@P10, SpecificPriorityValue),
    EntryPointId = COALESCE(@P13, @newEpId, EntryPointId),
    LastModificationTime = @now
WHERE TenantId=@P1 AND OrganizationUnitId=@P2 AND Id=@P3 AND IsDeleted=0;

COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
