WITH visible AS (
    SELECT d.*,f.FullyQualifiedName AS FolderName
    FROM dbo.QueueOrganizationUnits l
    JOIN dbo.QueueDefinitions d ON d.Id=l.QueueDefinitionId AND d.TenantId=l.TenantId AND d.IsDeleted=0
    LEFT JOIN dbo.OrganizationUnits f ON f.Id=d.OrganizationUnitId AND f.TenantId=d.TenantId
    WHERE l.TenantId=@P1 AND l.OrganizationUnitId=@P2 AND l.IsDeleted=0
      AND (@P3 IS NULL OR d.Id=@P3) AND (@P5 IS NULL OR l.QueueName=@P5)
)
SELECT CASE WHEN @P8=1 THEN (SELECT COUNT_BIG(*) FROM visible) END AS total,COALESCE((
    SELECT d.Id,LOWER(CONVERT(char(36),d.[Key])) AS [Key],d.Name,d.Description,d.Encrypted,d.MaxNumberOfRetries,
        d.AcceptAutomaticallyRetry,d.EnforceUniqueReference,d.SpecificDataJsonSchema,d.OutputDataJsonSchema,
        d.AnalyticsDataJsonSchema,d.SlaInMinutes,d.RiskSlaInMinutes,d.ReleaseId,
        CONVERT(varchar(23),d.CreationTime,126)+'Z' AS CreationTime,
        (SELECT TOP (1) ps.Id FROM dbo.ProcessSchedules ps WHERE ps.TenantId=d.TenantId
             AND ps.QueueDefinitionId=d.Id AND ps.IsDeleted=0 ORDER BY ps.Id) AS ProcessScheduleId,
        CONVERT(bit,CASE WHEN d.ReleaseId IS NULL THEN NULL WHEN EXISTS(SELECT 1 FROM dbo.Releases r WHERE r.TenantId=d.TenantId AND r.Id=d.ReleaseId
            AND r.OrganizationUnitId=@P2 AND r.IsDeleted=0) THEN 1 ELSE 0 END) AS IsProcessInCurrentFolder,
        (SELECT COUNT(*) FROM dbo.QueueOrganizationUnits linked WHERE linked.TenantId=d.TenantId
             AND linked.QueueDefinitionId=d.Id AND linked.IsDeleted=0) AS FoldersCount,
        d.OrganizationUnitId,d.FolderName AS OrganizationUnitFullyQualifiedName,
        JSON_QUERY(COALESCE((SELECT t.Name,t.DisplayName,t.Value,t.DisplayValue FROM dbo.QueueDefinitionTags link
            JOIN dbo.Tags t ON t.Id=link.TagId AND t.TenantId=d.TenantId AND t.IsDeleted=0
            WHERE link.QueueDefinitionId=d.Id ORDER BY t.Id FOR JSON PATH,INCLUDE_NULL_VALUES),N'[]')) AS Tags
    FROM visible d WHERE @P7>0 ORDER BY d.Id
    OFFSET @P6 ROWS FETCH NEXT (CASE WHEN @P7>0 THEN @P7 ELSE 1 END) ROWS ONLY
    FOR JSON PATH,INCLUDE_NULL_VALUES
),N'[]') AS items;
