SELECT
    COUNT_BIG(*) AS total,
    ISNULL((
        SELECT
            l.Id,
            CASE l.Level
                WHEN 0 THEN N'Trace'
                WHEN 1 THEN N'Debug'
                WHEN 2 THEN N'Info'
                WHEN 3 THEN N'Warn'
                WHEN 4 THEN N'Error'
                WHEN 5 THEN N'Fatal'
                ELSE N'Info'
            END AS [Level],
            l.WindowsIdentity,
            l.ProcessName,
            CONVERT(nvarchar(40), l.TimeStamp, 127) + N'Z' AS [TimeStamp],
            l.Message,
            LOWER(CONVERT(nvarchar(36), l.JobKey)) AS JobKey,
            l.RawMessage,
            l.RobotName,
            l.HostMachineName,
            l.MachineId,
            CAST(NULL AS nvarchar(40)) AS RuntimeType
        FROM dbo.Logs l
        WHERE l.TenantId = @P1
          AND (@P2 IS NULL OR l.OrganizationUnitId = @P2)
          AND (@P3 IS NULL OR l.Id = @P3)
          AND (@P4 IS NULL OR l.Level = @P4)
          AND (@P5 IS NULL OR l.JobKey = @P5)
          AND (@P6 IS NULL OR l.ProcessName = @P6)
          AND (@P7 IS NULL OR l.MachineId = @P7)
        ORDER BY
            CASE WHEN @P10 = 1 THEN l.Id ELSE 0 END DESC,
            CASE WHEN @P10 = 0 THEN l.Id ELSE 0 END ASC
        OFFSET @P8 ROWS FETCH NEXT @P9 ROWS ONLY
        FOR JSON PATH, INCLUDE_NULL_VALUES
    ), N'[]') AS items
FROM dbo.Logs l
WHERE l.TenantId = @P1
  AND (@P2 IS NULL OR l.OrganizationUnitId = @P2)
  AND (@P3 IS NULL OR l.Id = @P3)
  AND (@P4 IS NULL OR l.Level = @P4)
  AND (@P5 IS NULL OR l.JobKey = @P5)
  AND (@P6 IS NULL OR l.ProcessName = @P6)
  AND (@P7 IS NULL OR l.MachineId = @P7);
