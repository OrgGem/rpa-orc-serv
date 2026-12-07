SELECT ISNULL((
    SELECT CAST(NULL AS nvarchar(1)) AS RobotKey,
           r.Name AS ProcessName,
           r.Description AS ProcessDescription,
           LOWER(CONVERT(nvarchar(36), r.[Key])) AS ReleaseKey,
           r.ProcessKey AS PackageId,
           ISNULL(rv.VersionNumber, N'') AS PackageVersion,
           CASE r.TargetFramework
               WHEN 1 THEN N'Windows'
               WHEN 2 THEN N'Portable'
               ELSE N'Legacy'
           END AS TargetFramework,
           r.InputArguments,
           CAST(NULL AS nvarchar(1)) AS InternalArguments,
           r.OrganizationUnitId AS FolderId,
           ou.DisplayName AS FolderName,
           ou.FullyQualifiedName AS FolderFullyQualifiedName,
           r.RequiresUserInteraction,
           CAST(0 AS bit) AS IsFromPersonalWorkspace,
           ep.Path AS EntryPointPath,
           LOWER(CONVERT(nvarchar(36), r.FeedId)) AS FeedId
    FROM dbo.Releases r
    JOIN dbo.MachineOrganizationUnits mou
      ON mou.TenantId=r.TenantId AND mou.OrganizationUnitId=r.OrganizationUnitId
     AND mou.MachineId=@P2 AND mou.IsDeleted=0
    JOIN dbo.OrganizationUnits ou
      ON ou.Id=r.OrganizationUnitId AND ou.TenantId=r.TenantId AND ou.IsDeleted=0 AND ou.IsActive=1
    OUTER APPLY (
        SELECT TOP (1) v.VersionNumber
        FROM dbo.ReleaseVersions v
        WHERE v.ReleaseId=r.Id AND v.IsDeleted=0
        ORDER BY v.CreationTime DESC, v.Id DESC
    ) rv
    LEFT JOIN dbo.PackageEntryPoints ep ON ep.Id=r.EntryPointId
    WHERE r.TenantId=@P1
      AND r.IsDeleted=0
      AND (@P3 IS NULL OR r.OrganizationUnitId=@P3)
    ORDER BY r.Id ASC
    FOR JSON PATH, INCLUDE_NULL_VALUES
), N'[]') AS items;
