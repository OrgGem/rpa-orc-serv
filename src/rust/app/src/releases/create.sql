SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();

IF EXISTS (
    SELECT 1 FROM dbo.Releases WITH (UPDLOCK, HOLDLOCK)
    WHERE TenantId=@P1 AND OrganizationUnitId=@P2 AND Name=@P3 AND IsDeleted=0
)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status, CAST(NULL AS bigint) AS id;
    RETURN;
END;

DECLARE @normId nvarchar(256) = LOWER(@P4);
DECLARE @normVer nvarchar(128) = LOWER(@P5);

IF NOT EXISTS (
    SELECT 1 FROM dbo.PackageDefinitions WITH (HOLDLOCK)
    WHERE FeedId=@P6 AND NormalizedId=@normId AND NormalizedVersion=@normVer AND IsDeleted=0
)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(2 AS int) AS status, CAST(NULL AS bigint) AS id;
    RETURN;
END;

DECLARE @metaId bigint, @projectType int, @multiEp bit, @reqUi bit, @tf int, @attended bit, @epId bigint;
SELECT TOP (1)
       @metaId = pm.Id,
       @projectType = CASE WHEN pm.ProjectType = 5 THEN 5 ELSE 1 END,
       @multiEp = pm.SupportsMultipleEntryPoints,
       @reqUi = pm.RequiresUserInteraction,
       @tf = pm.TargetFramework,
       @attended = ISNULL(pm.IsAttended, CAST(0 AS bit))
FROM dbo.PackageMetadata pm
WHERE pm.FeedId=@P6 AND LOWER(pm.Identifier)=@normId AND LOWER(pm.Version)=@normVer AND pm.IsDeleted=0
ORDER BY pm.Id DESC;

IF @metaId IS NOT NULL
BEGIN
    SELECT TOP (1) @epId = ep.Id
    FROM dbo.PackageEntryPoints ep
    WHERE ep.PackageMetadataId=@metaId
      AND (@P12 IS NULL OR ep.Id=@P12)
      AND (@P13 IS NULL OR ep.Path=@P13)
    ORDER BY ep.Id ASC;
END;

DECLARE @unattended bit = CASE WHEN ISNULL(@attended, 0) = 1 THEN 0 ELSE 1 END;
DECLARE @specPri int = COALESCE(@P10, CASE @P9 WHEN -1 THEN 25 WHEN 1 THEN 65 ELSE 45 END);

INSERT dbo.Releases (
    TenantId, OrganizationUnitId, [Key], Name, Description, ProcessKey,
    Unattended, AllowMultiInstance, InputArguments, IsDeleted, CreationTime,
    AutoUpdate, JobPriority, SpecificPriorityValue, ProcessType,
    SupportsMultipleEntryPoints, RequiresUserInteraction, FeedId, EntryPointId,
    TargetFramework, IsAttended, RemoteControlAccess
)
VALUES (
    @P1, @P2, NEWID(), @P3, @P7, @P4,
    @unattended, 1, @P8, 0, @now,
    @P11, @P9, @specPri, ISNULL(@projectType, 1),
    ISNULL(@multiEp, 0), ISNULL(@reqUi, 0), @P6, @epId,
    ISNULL(@tf, 1), ISNULL(@attended, 0), 0
);
DECLARE @id bigint = CONVERT(bigint, SCOPE_IDENTITY());

INSERT dbo.ReleaseVersions (ReleaseId, VersionNumber, IsDeleted, CreationTime, PackageMetadataId)
VALUES (@id, @P5, 0, @now, @metaId);

COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status, @id AS id;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
