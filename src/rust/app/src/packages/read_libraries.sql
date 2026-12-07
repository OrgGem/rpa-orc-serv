WITH ranked AS (
    SELECT pd.*,
           pm.ProjectType,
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
           CONCAT(r.Identifier, N':', r.Version) AS CompositeKey
    FROM ranked r
    WHERE (@P5 = 0 OR r.rn = 1)
      AND (@P3 IS NULL OR CONCAT(r.Identifier, N':', r.Version)=@P3)
      AND (@P4 IS NULL OR ISNULL(r.Title, r.Identifier)=@P4)
)
SELECT COUNT_BIG(*) AS total,
       ISNULL((
           SELECT CONVERT(varchar(33), f.Created, 127) + 'Z' AS Created,
                  CONVERT(varchar(33), f.LastUpdated, 127) + 'Z' AS LastUpdated,
                  f.Owners,
                  f.IconUrl,
                  f.Summary,
                  f.PackageSize,
                  f.IsPrerelease,
                  ISNULL(f.Title, f.Identifier) AS Title,
                  f.Version,
                  f.CompositeKey AS [Key],
                  f.Description,
                  CONVERT(varchar(33), f.Published, 127) + 'Z' AS Published,
                  f.SemVer2IsAbsoluteLatest AS IsLatestVersion,
                  f.ReleaseNotes,
                  f.Authors,
                  CASE ISNULL(f.ProjectType, 2)
                      WHEN 1 THEN N'Process'
                      WHEN 2 THEN N'ProcessLibrary'
                      WHEN 3 THEN N'BusinessProcess'
                      WHEN 4 THEN N'BusinessProcessLibrary'
                      WHEN 5 THEN N'TestAutomationProcess'
                      ELSE N'ProcessLibrary'
                  END AS ProjectType,
                  f.Tags,
                  CAST(0 AS bit) AS IsCompiled,
                  f.LicenseUrl,
                  f.ProjectUrl,
                  f.CompositeKey AS Id
           FROM filtered f
           ORDER BY f.Identifier ASC, f.ComparableVersion DESC, f.Id DESC
           OFFSET @P6 ROWS FETCH NEXT @P7 ROWS ONLY
           FOR JSON PATH, INCLUDE_NULL_VALUES
       ), N'[]') AS items
FROM filtered;
