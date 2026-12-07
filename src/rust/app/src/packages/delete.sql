SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();
DECLARE @fullPath nvarchar(max);

SELECT @fullPath = FullPath
FROM dbo.PackageDefinitions WITH (UPDLOCK, HOLDLOCK)
WHERE FeedId=@P1 AND NormalizedId=@P2 AND NormalizedVersion=@P3 AND IsDeleted=0;

IF @fullPath IS NULL
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status, CAST(NULL AS nvarchar(max)) AS FullPath;
    RETURN;
END;

IF @P4 IS NOT NULL AND EXISTS (
    SELECT 1 FROM dbo.Releases r
    JOIN dbo.ReleaseVersions rv ON rv.ReleaseId=r.Id AND rv.IsDeleted=0
    WHERE r.TenantId=@P4 AND r.IsDeleted=0
      AND LOWER(r.ProcessKey)=@P2 AND LOWER(rv.VersionNumber)=@P3
      AND (r.FeedId=@P1 OR r.FeedId IS NULL)
)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(2 AS int) AS status, CAST(NULL AS nvarchar(max)) AS FullPath;
    RETURN;
END;

UPDATE dbo.PackageDefinitions
SET IsDeleted=1, DeletionTime=@now, LastModificationTime=@now,
    SemVer1IsAbsoluteLatest=0, SemVer1IsLatest=0, SemVer2IsAbsoluteLatest=0, SemVer2IsLatest=0
WHERE FeedId=@P1 AND NormalizedId=@P2 AND NormalizedVersion=@P3 AND IsDeleted=0;

UPDATE dbo.PackageMetadata
SET IsDeleted=1, DeletionTime=@now, LastModificationTime=@now
WHERE FeedId=@P1 AND LOWER(Identifier)=@P2 AND LOWER(Version)=@P3 AND IsDeleted=0;

;WITH abs_top AS (
    SELECT TOP (1) Id FROM dbo.PackageDefinitions
    WHERE FeedId=@P1 AND NormalizedId=@P2 AND IsDeleted=0
    ORDER BY ComparableVersion DESC, Id DESC
)
UPDATE d SET SemVer2IsAbsoluteLatest=1, SemVer1IsAbsoluteLatest=CASE WHEN d.IsSemVer2=0 THEN 1 ELSE 0 END
FROM dbo.PackageDefinitions d JOIN abs_top t ON t.Id=d.Id;

;WITH rel_top AS (
    SELECT TOP (1) Id FROM dbo.PackageDefinitions
    WHERE FeedId=@P1 AND NormalizedId=@P2 AND IsDeleted=0 AND IsPrerelease=0
    ORDER BY ComparableVersion DESC, Id DESC
)
UPDATE d SET SemVer2IsLatest=1, SemVer1IsLatest=CASE WHEN d.IsSemVer2=0 THEN 1 ELSE 0 END
FROM dbo.PackageDefinitions d JOIN rel_top t ON t.Id=d.Id;

COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status, @fullPath AS FullPath;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
