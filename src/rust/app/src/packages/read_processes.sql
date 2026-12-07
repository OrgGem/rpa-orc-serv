WITH ranked AS (
    SELECT pd.*,
           pm.InputArguments,
           pm.OutputArguments,
           pm.ProjectType,
           pm.SupportsMultipleEntryPoints,
           pm.MainEntryPointPath,
           pm.RequiresUserInteraction,
           pm.IsAttended,
           pm.TargetFramework,
           pm.Id AS MetadataId,
           ROW_NUMBER() OVER (PARTITION BY pd.NormalizedId ORDER BY pd.ComparableVersion DESC, pd.Id DESC) AS rn
    FROM dbo.PackageDefinitions pd
    LEFT JOIN dbo.PackageMetadata pm
      ON pm.FeedId=pd.FeedId AND pm.Identifier=pd.Identifier AND pm.Version=pd.Version AND pm.IsDeleted=0
    WHERE pd.FeedId=@P1
      AND pd.IsDeleted=0
      AND (@P2 IS NULL OR pd.Identifier=@P2)
),
filtered AS (
    SELECT r.*,
           CONCAT(r.Identifier, N':', r.Version) AS CompositeKey,
           CONVERT(bit, CASE WHEN EXISTS (
               SELECT 1 FROM dbo.Releases rel
               WHERE rel.TenantId=@P5 AND rel.ProcessKey=r.Identifier AND rel.IsDeleted=0
           ) THEN 1 ELSE 0 END) AS IsActive
    FROM ranked r
    WHERE (@P6 = 0 OR r.rn = 1)
      AND (@P3 IS NULL OR CONCAT(r.Identifier, N':', r.Version)=@P3)
      AND (@P4 IS NULL OR ISNULL(r.Title, r.Identifier)=@P4)
)
SELECT COUNT_BIG(*) AS total,
       ISNULL((
           SELECT f.IsActive,
                  JSON_QUERY((
                      SELECT f.InputArguments AS [Input],
                             f.OutputArguments AS [Output]
                      FOR JSON PATH, INCLUDE_NULL_VALUES, WITHOUT_ARRAY_WRAPPER
                  )) AS Arguments,
                  ISNULL(f.SupportsMultipleEntryPoints, CAST(0 AS bit)) AS SupportsMultipleEntryPoints,
                  f.MainEntryPointPath,
                  ISNULL(f.RequiresUserInteraction, CAST(0 AS bit)) AS RequiresUserInteraction,
                  ISNULL(f.IsAttended, CAST(0 AS bit)) AS IsAttended,
                  CASE ISNULL(f.TargetFramework, 1)
                      WHEN 1 THEN N'Windows'
                      WHEN 2 THEN N'Portable'
                      ELSE N'Legacy'
                  END AS TargetFramework,
                  ISNULL(f.Title, f.Identifier) AS Title,
                  f.Version,
                  f.CompositeKey AS [Key],
                  f.Description,
                  CONVERT(varchar(33), f.Published, 127) + 'Z' AS Published,
                  f.SemVer2IsAbsoluteLatest AS IsLatestVersion,
                  f.ReleaseNotes,
                  f.Authors,
                  CASE ISNULL(f.ProjectType, 1)
                      WHEN 1 THEN N'Process'
                      WHEN 2 THEN N'ProcessLibrary'
                      WHEN 3 THEN N'BusinessProcess'
                      WHEN 4 THEN N'BusinessProcessLibrary'
                      WHEN 5 THEN N'TestAutomationProcess'
                      ELSE N'Undefined'
                  END AS ProjectType,
                  f.Tags,
                  CAST(0 AS bit) AS IsCompiled,
                  f.LicenseUrl,
                  f.ProjectUrl,
                  f.CompositeKey AS Id
           FROM filtered f
           ORDER BY f.Identifier ASC, f.ComparableVersion DESC, f.Id DESC
           OFFSET @P7 ROWS FETCH NEXT @P8 ROWS ONLY
           FOR JSON PATH, INCLUDE_NULL_VALUES
       ), N'[]') AS items
FROM filtered;
