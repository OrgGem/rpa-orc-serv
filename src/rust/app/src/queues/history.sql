DECLARE @rootId bigint = NULL;
SELECT @rootId = COALESCE(i.AncestorId, i.Id)
FROM dbo.QueueOrganizationUnits l
JOIN dbo.QueueDefinitions d ON d.Id = l.QueueDefinitionId AND d.TenantId = l.TenantId AND d.IsDeleted = 0
JOIN dbo.QueueItems i ON i.QueueDefinitionId = d.Id AND i.TenantId = d.TenantId AND i.IsDeleted = 0
WHERE l.TenantId = @P1 AND l.OrganizationUnitId = @P2 AND l.IsDeleted = 0 AND i.Id = @P3;

IF @rootId IS NULL
BEGIN
    SELECT CAST(1 AS int) AS status, CAST(NULL AS bigint) AS total, N'[]' AS items;
    RETURN;
END;

WITH visible AS (
    SELECT i.*, d.Encrypted AS DefinitionEncrypted, origin.FullyQualifiedName AS FolderName
    FROM dbo.QueueOrganizationUnits l
    JOIN dbo.QueueDefinitions d ON d.Id = l.QueueDefinitionId AND d.TenantId = l.TenantId AND d.IsDeleted = 0
    JOIN dbo.QueueItems i ON i.QueueDefinitionId = d.Id AND i.TenantId = d.TenantId AND i.IsDeleted = 0
    LEFT JOIN dbo.OrganizationUnits origin ON origin.TenantId = i.TenantId AND origin.Id = i.OrganizationUnitId
    WHERE l.TenantId = @P1 AND l.OrganizationUnitId = @P2 AND l.IsDeleted = 0
      AND (i.Id = @rootId OR i.AncestorId = @rootId)
)
SELECT
    CAST(0 AS int) AS status,
    CASE WHEN @P6 = 1 THEN (SELECT COUNT_BIG(*) FROM visible) END AS total,
    COALESCE((
        SELECT i.Id, LOWER(CONVERT(char(36), i.[Key])) AS [Key], i.QueueDefinitionId, i.Reference, i.ReviewerUserId,
            CASE i.Status WHEN 0 THEN 'New' WHEN 1 THEN 'InProgress' WHEN 2 THEN 'Failed' WHEN 3 THEN 'Successful'
                          WHEN 4 THEN 'Abandoned' WHEN 5 THEN 'Retried' WHEN 6 THEN 'Deleted' END AS Status,
            CASE i.ReviewStatus WHEN 0 THEN 'None' WHEN 1 THEN 'InReview' WHEN 2 THEN 'Verified'
                                WHEN 3 THEN 'Retried' END AS ReviewStatus,
            CASE i.Priority WHEN 0 THEN 'High' WHEN 1 THEN 'Normal' WHEN 2 THEN 'Low' END AS Priority,
            CONVERT(bit, CASE WHEN i.DefinitionEncrypted = 1 OR i.Encrypted = 1 THEN 1 ELSE 0 END) AS Encrypted,
            protected.SpecificData, protected.OutputData, protected.AnalyticsData,
            JSON_QUERY(CASE WHEN ISJSON(protected.SpecificData) = 1 THEN protected.SpecificData END, '$.DynamicProperties') AS SpecificContent,
            JSON_QUERY(CASE WHEN ISJSON(protected.OutputData) = 1 THEN protected.OutputData END, '$.DynamicProperties') AS Output,
            JSON_QUERY(CASE WHEN ISJSON(protected.AnalyticsData) = 1 THEN protected.AnalyticsData END, '$.DynamicProperties') AS Analytics,
            CASE i.ProcessingExceptionType WHEN 0 THEN 'ApplicationException' WHEN 1 THEN 'BusinessException' END AS ProcessingExceptionType,
            JSON_QUERY((
                SELECT i.ProcessingExceptionReason AS Reason, i.ProcessingExceptionDetails AS Details,
                       i.ProcessingExceptionAssociatedImageFilePath AS AssociatedImageFilePath,
                       CONVERT(varchar(23), i.ProcessingExceptionCreationTime, 126) + 'Z' AS CreationTime,
                       CASE i.ProcessingExceptionType WHEN 0 THEN 'ApplicationException' WHEN 1 THEN 'BusinessException' END AS Type
                WHERE i.ProcessingExceptionType IS NOT NULL AND i.Encrypted = 0 AND i.DefinitionEncrypted = 0
                FOR JSON PATH, INCLUDE_NULL_VALUES, WITHOUT_ARRAY_WRAPPER
            )) AS ProcessingException,
            CONVERT(varchar(23), i.CreationTime, 126) + 'Z' AS CreationTime,
            CONVERT(varchar(23), i.DeferDate, 126) + 'Z' AS DeferDate,
            CONVERT(varchar(23), i.DueDate, 126) + 'Z' AS DueDate,
            CONVERT(varchar(23), i.RiskSlaDate, 126) + 'Z' AS RiskSlaDate,
            CONVERT(varchar(23), i.StartProcessing, 126) + 'Z' AS StartProcessing,
            CONVERT(varchar(23), i.EndProcessing, 126) + 'Z' AS EndProcessing,
            i.SecondsInPreviousAttempts, i.AncestorId, i.RetryNumber, protected.Progress,
            CONVERT(varbinary(8), i.RowVersion) AS RowVersion,
            i.OrganizationUnitId, i.FolderName AS OrganizationUnitFullyQualifiedName
        FROM visible i
        OUTER APPLY (
            SELECT i.SpecificData, i.Output AS OutputData, i.AnalyticsData, i.Progress
            WHERE i.Encrypted = 0 AND i.DefinitionEncrypted = 0
        ) protected
        WHERE @P5 > 0
        ORDER BY i.RetryNumber ASC, i.Id ASC
        OFFSET @P4 ROWS FETCH NEXT (CASE WHEN @P5 > 0 THEN @P5 ELSE 1 END) ROWS ONLY
        FOR JSON PATH, INCLUDE_NULL_VALUES
    ), N'[]') AS items;
