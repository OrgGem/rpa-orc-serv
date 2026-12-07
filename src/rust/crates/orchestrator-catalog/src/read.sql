-- All keys, grants and selectors belong to one verified request. No application tables are modified.
SET NOCOUNT ON;
DECLARE @account uniqueidentifier=@P1, @tenant uniqueidentifier=@P2;
DECLARE @mode nvarchar(8)=@P4, @folder uniqueidentifier=@P5;
DECLARE @grants TABLE(folder uniqueidentifier, kind nvarchar(450));
INSERT @grants SELECT folder,kind FROM OPENJSON(@P3)
    WITH (folder uniqueidentifier '$.folder',kind nvarchar(450) '$.kind');

DECLARE @visible TABLE(Id bigint PRIMARY KEY);
INSERT @visible SELECT e.Id FROM resx.Entities e
WHERE e.AccountKey=@account AND e.TenantKey=@tenant AND e.SearchState=0 AND EXISTS (
  SELECT 1 FROM @grants g WHERE g.kind=e.EntityType AND (
    (e.[Scope]=1 AND g.folder IS NULL AND @mode IN (N'all',N'tenant')) OR
    (e.[Scope]=2 AND g.folder IS NOT NULL AND @mode IN (N'all',N'folder')
       AND (@mode=N'all' OR @folder=g.folder) AND EXISTS (
        SELECT 1 FROM resx.EntityFolders l JOIN resx.Folders f ON f.Id=l.FolderId
        WHERE l.EntityId=e.Id AND l.AccountKey=@account AND l.TenantKey=@tenant
          AND f.AccountKey=@account AND f.TenantKey=@tenant AND f.[Key]=g.folder
    ))
  )
);
DECLARE @filtered TABLE(Id bigint PRIMARY KEY);
INSERT @filtered SELECT e.Id FROM resx.Entities e JOIN @visible v ON v.Id=e.Id
WHERE (@P6 IS NULL OR e.EntityType=@P6) AND (@P7 IS NULL OR CHARINDEX(@P7,e.DisplayName)>0)
AND (@P10 IS NULL OR EXISTS(
    SELECT 1 FROM resx.EntityDependencies d JOIN resx.Entities parent ON parent.Id=d.EntityId
        JOIN @visible p ON p.Id=parent.Id
    WHERE d.DependsOnId=e.Id AND d.AccountKey=@account AND d.TenantKey=@tenant AND parent.EntityKey=@P10
));
DECLARE @json nvarchar(max)=(
    SELECT LOWER(CONVERT(char(36),e.EntityKey)) AS entityKey,e.DisplayName AS name,e.[Description] AS description,e.EntityType AS entityType,
        JSON_QUERY(CASE WHEN @P10 IS NULL THEN (
            SELECT NULL AS [key],t.DisplayName AS displayName,t.NormalizedName AS name,t.DisplayValue AS displayValue,
                   t.NormalizedValue AS value,CASE t.[Type] WHEN 0 THEN 'Label' WHEN 1 THEN 'KeyValue' END AS [type],
                   LOWER(CONVERT(char(36),e.AccountKey)) AS accountKey,LOWER(CONVERT(char(36),e.TenantKey)) AS tenantKey,NULL AS userKey
            FROM resx.EntityTags et JOIN resx.Tags t ON t.Id=et.TagId
            WHERE et.EntityId=e.Id AND et.AccountKey=@account AND et.TenantKey=@tenant AND t.AccountKey=@account
              AND (t.TenantKey IS NULL OR t.TenantKey=@tenant)
            ORDER BY t.Id FOR JSON PATH, INCLUDE_NULL_VALUES) END) AS tags,
        JSON_QUERY(CASE WHEN @P10 IS NULL THEN (
            SELECT f.Id AS id,LOWER(CONVERT(char(36),f.[Key])) AS [key],f.DisplayName AS displayName,f.Code AS code,
                f.FullyQualifiedName AS fullyQualifiedName,CONVERT(varchar(33),f.[Timestamp],126) AS [timestamp],
                LOWER(CONVERT(char(36),f.TenantKey)) AS tenantKey,LOWER(CONVERT(char(36),f.AccountKey)) AS accountKey,
                LOWER(CONVERT(char(36),f.UserKey)) AS userKey,
                CASE f.[Type] WHEN 0 THEN 'Standard' WHEN 1 THEN 'Personal' WHEN 2 THEN 'Virtual' WHEN 3 THEN 'Solution' END AS [type],
                NULL AS permissions
            FROM resx.EntityFolders l JOIN resx.Folders f ON f.Id=l.FolderId
            WHERE l.EntityId=e.Id AND l.AccountKey=@account AND l.TenantKey=@tenant
              AND f.AccountKey=@account AND f.TenantKey=@tenant AND EXISTS(SELECT 1 FROM @grants g WHERE g.folder=f.[Key] AND g.kind=e.EntityType)
            ORDER BY f.FullyQualifiedName,f.Id FOR JSON PATH, INCLUDE_NULL_VALUES) END) AS folders,
        e.[Source] AS source,CASE e.[Scope] WHEN 0 THEN 'Account' WHEN 1 THEN 'Tenant' WHEN 2 THEN 'Folder' END AS scope,
        CASE e.SearchState WHEN 0 THEN 'Indexed' WHEN 1 THEN 'Hidden' END AS searchState,CONVERT(varchar(33),e.[Timestamp],126) AS [timestamp],
        NULL AS folderKey,LOWER(CONVERT(char(36),e.TenantKey)) AS tenantKey,LOWER(CONVERT(char(36),e.AccountKey)) AS accountKey,
        LOWER(CONVERT(char(36),e.UserKey)) AS userKey,
        JSON_QUERY(COALESCE((SELECT N'['+STRING_AGG(CONVERT(nvarchar(max),N'"'+LOWER(CONVERT(char(36),dep.EntityKey))+N'"'),N',')
               WITHIN GROUP (ORDER BY d.Id)+N']' FROM resx.EntityDependencies d
               JOIN resx.Entities dep ON dep.Id=d.DependsOnId JOIN @visible v ON v.Id=dep.Id
               WHERE d.EntityId=e.Id AND d.AccountKey=@account AND d.TenantKey=@tenant),N'[]')) AS dependencies
    FROM resx.Entities e JOIN @filtered m ON m.Id=e.Id
    WHERE @P9>0
    ORDER BY e.DisplayName,e.Id OFFSET @P8 ROWS FETCH NEXT (CASE WHEN @P9>0 THEN @P9 ELSE 1 END) ROWS ONLY FOR JSON PATH, INCLUDE_NULL_VALUES
);
SET @json=COALESCE(NULLIF(@json,N''),N'[]');
SELECT CASE WHEN @P10 IS NOT NULL THEN @json ELSE
    (SELECT (SELECT COUNT_BIG(*) FROM @filtered) AS [count],JSON_QUERY(@json) AS value FOR JSON PATH,WITHOUT_ARRAY_WRAPPER)
    END AS body;
