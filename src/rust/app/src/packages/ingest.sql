SET NOCOUNT ON;
-- The caller commits after the package file has been written successfully.
DECLARE @now datetime = GETUTCDATE();

IF EXISTS (
    SELECT 1 FROM dbo.PackageDefinitions WITH (UPDLOCK, HOLDLOCK)
    WHERE FeedId=@P1 AND NormalizedId=@P3 AND NormalizedVersion=@P5 AND IsDeleted=0
)
BEGIN
    SELECT CAST(1 AS int) AS status;
    RETURN;
END;

INSERT dbo.PackageDefinitions (
    TenantId, CreationTime, IsDeleted,
    Identifier, Version, ComparableVersion, Title, Authors, Owners,
    IconUrl, LicenseUrl, ProjectUrl, RequireLicenseAcceptance, DevelopmentDependency,
    Description, Summary, ReleaseNotes, Language, Tags, Copyright,
    DownloadCount, Listed, IsSemVer2, Dependencies, PackageSize, PackageHash, PackageHashAlgorithm,
    LastUpdated, Created, FullPath, NormalizedVersion,
    SemVer1IsAbsoluteLatest, SemVer1IsLatest, SemVer2IsAbsoluteLatest, SemVer2IsLatest,
    IsPrerelease, Published, FeedId, EventTime, [Key]
)
VALUES (
    @P2, @now, 0,
    @P4, @P6, @P7, @P8, @P9, @P10,
    @P11, @P12, @P13, @P14, 0,
    @P15, @P16, @P17, @P18, @P19, @P20,
    0, 1, @P21, @P22, @P23, @P24, N'SHA512',
    @now, @now, @P25, @P5,
    0, 0, 0, 0,
    @P26, @now, @P1, @now, NEWID()
);

-- Recompute latest flags across active versions of (FeedId, NormalizedId)
UPDATE dbo.PackageDefinitions
SET SemVer1IsAbsoluteLatest=0, SemVer1IsLatest=0, SemVer2IsAbsoluteLatest=0, SemVer2IsLatest=0
WHERE FeedId=@P1 AND NormalizedId=@P3 AND IsDeleted=0;

;WITH abs_top AS (
    SELECT TOP (1) Id FROM dbo.PackageDefinitions
    WHERE FeedId=@P1 AND NormalizedId=@P3 AND IsDeleted=0
    ORDER BY ComparableVersion DESC, Id DESC
)
UPDATE d SET SemVer2IsAbsoluteLatest=1, SemVer1IsAbsoluteLatest=CASE WHEN d.IsSemVer2=0 THEN 1 ELSE 0 END
FROM dbo.PackageDefinitions d JOIN abs_top t ON t.Id=d.Id;

;WITH rel_top AS (
    SELECT TOP (1) Id FROM dbo.PackageDefinitions
    WHERE FeedId=@P1 AND NormalizedId=@P3 AND IsDeleted=0 AND IsPrerelease=0
    ORDER BY ComparableVersion DESC, Id DESC
)
UPDATE d SET SemVer2IsLatest=1, SemVer1IsLatest=CASE WHEN d.IsSemVer2=0 THEN 1 ELSE 0 END
FROM dbo.PackageDefinitions d JOIN rel_top t ON t.Id=d.Id;

IF @P2 IS NOT NULL
BEGIN
    UPDATE dbo.PackageMetadata
    SET IsDeleted=1, DeletionTime=@now
    WHERE FeedId=@P1 AND Identifier=@P4 AND Version=@P6 AND IsDeleted=0;

    INSERT dbo.PackageMetadata (
        TenantId, Identifier, Version, InputArguments, OutputArguments,
        IsDeleted, CreationTime, ProjectType, SupportsMultipleEntryPoints,
        RequiresUserInteraction, FeedId, ProjectJson, TargetFramework,
        MainEntryPointPath, IsAttended, IsCompiled, Tags
    )
    VALUES (
        @P2, @P4, @P6, @P27, @P28,
        0, @now, @P29, @P30,
        @P31, @P1, @P32, @P33,
        @P34, @P35, 0, @P19
    );
    DECLARE @metaId bigint = CONVERT(bigint, SCOPE_IDENTITY());
    DECLARE @mainEpId bigint = NULL;

    INSERT dbo.PackageEntryPoints (
        PackageMetadataId, UniqueId, Path, InputArguments, OutputArguments, CreationTime
    )
    SELECT @metaId, ep.UniqueId, ep.Path, ep.InputArguments, ep.OutputArguments, @now
    FROM OPENJSON(@P36) WITH (
        UniqueId uniqueidentifier '$.UniqueId',
        Path nvarchar(520) '$.Path',
        InputArguments nvarchar(max) '$.InputArguments',
        OutputArguments nvarchar(max) '$.OutputArguments'
    ) ep;

    SELECT TOP (1) @mainEpId = Id
    FROM dbo.PackageEntryPoints
    WHERE PackageMetadataId=@metaId
    ORDER BY CASE WHEN Path=@P34 THEN 0 ELSE 1 END, Id ASC;

    IF @P26 = 0
    BEGIN
        DECLARE @updatedReleases TABLE (Id bigint PRIMARY KEY);
        INSERT dbo.ReleaseVersions (ReleaseId, VersionNumber, IsDeleted, CreationTime, PackageMetadataId)
        OUTPUT inserted.ReleaseId INTO @updatedReleases(Id)
        SELECT r.Id, @P6, 0, @now, @metaId
        FROM dbo.Releases r
        WHERE r.TenantId=@P2
          AND r.IsDeleted=0
          AND r.AutoUpdate=1
          AND r.ProcessKey=@P4
          AND (r.FeedId=@P1 OR r.FeedId IS NULL);

        UPDATE r
        SET EntryPointId=COALESCE(@mainEpId, r.EntryPointId),
            LastModificationTime=@now
        FROM dbo.Releases r
        JOIN @updatedReleases u ON u.Id=r.Id;
    END;
END;

SELECT CAST(0 AS int) AS status;
