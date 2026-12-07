WITH runtimes AS (
    SELECT s.Id AS SessionId,
           m.Id AS MachineId,
           m.Name AS MachineName,
           s.HostMachineName,
           N'Unattended' AS RuntimeType,
           CASE m.Type WHEN 1 THEN N'Template' ELSE N'Standard' END AS MachineType,
           CASE m.Scope
               WHEN 1 THEN N'Shared'
               WHEN 2 THEN N'PersonalWorkspace'
               WHEN 3 THEN N'Cloud'
               WHEN 4 THEN N'Serverless'
               ELSE N'Default'
           END AS MachineScope,
           CASE s.State
               WHEN 0 THEN N'Available'
               WHEN 1 THEN N'Busy'
               WHEN 2 THEN N'Disconnected'
               ELSE N'Unknown'
           END AS Status,
           s.IsUnresponsive,
           CAST(m.UnattendedSlots AS bigint) AS Runtimes,
           CAST((
               SELECT COUNT(*) FROM dbo.Jobs j
               WHERE j.TenantId=s.TenantId AND j.MachineId=m.Id AND j.HostMachineName=s.HostMachineName
                 AND j.IsDeleted=0 AND j.State IN (1, 2, 3)
           ) AS bigint) AS UsedRuntimes,
           s.ServiceUsername AS ServiceUserName,
           CONVERT(varchar(33), s.ReportingTime, 127) + 'Z' AS ReportingTime,
           s.Version,
           CASE WHEN s.DebugModeExpirationDate IS NOT NULL
                THEN CONVERT(varchar(33), s.DebugModeExpirationDate, 127) + 'Z'
                ELSE NULL END AS DebugModeExpirationDate,
           CASE s.Platform
               WHEN 1 THEN N'Windows'
               WHEN 2 THEN N'Linux'
               WHEN 3 THEN N'OSX'
               ELSE N'Unknown'
           END AS Platform,
           s.EndpointDetection,
           CAST(0 AS int) AS TriggersCount
    FROM dbo.Sessions s
    JOIN dbo.Machines m ON m.Id=s.MachineId AND m.TenantId=s.TenantId AND m.IsDeleted=0
    WHERE s.TenantId=@P1
      AND s.IsDeleted=0
      AND s.RobotId IS NULL
      AND (@P2 IS NULL OR EXISTS (
          SELECT 1 FROM dbo.MachineOrganizationUnits mou
          WHERE mou.TenantId=s.TenantId AND mou.MachineId=m.Id
            AND mou.OrganizationUnitId=@P2 AND mou.IsDeleted=0
      ))
)
SELECT COUNT_BIG(*) AS total,
       ISNULL((
           SELECT * FROM runtimes
           ORDER BY SessionId ASC
           OFFSET @P3 ROWS FETCH NEXT @P4 ROWS ONLY
           FOR JSON PATH, INCLUDE_NULL_VALUES
       ), N'[]') AS items
FROM runtimes;
