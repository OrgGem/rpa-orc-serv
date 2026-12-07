WITH filtered AS (
    SELECT m.Id,
           m.[Key],
           m.LicenseKey,
           m.Name,
           m.Description,
           CASE m.Type WHEN 1 THEN N'Template' ELSE N'Standard' END AS [Type],
           CASE m.Scope
               WHEN 1 THEN N'Shared'
               WHEN 2 THEN N'PersonalWorkspace'
               WHEN 3 THEN N'Cloud'
               WHEN 4 THEN N'Serverless'
               ELSE N'Default'
           END AS Scope,
           m.NonProductionSlots,
           m.UnattendedSlots,
           m.HeadlessSlots,
           m.TestAutomationSlots,
           m.AutomationCloudSlots,
           m.AutomationCloudTestAutomationSlots,
           CASE m.AutomationType
               WHEN 1 THEN N'Foreground'
               WHEN 2 THEN N'Background'
               ELSE N'Any'
           END AS AutomationType,
           CASE m.TargetFramework
               WHEN 1 THEN N'Windows'
               WHEN 2 THEN N'Portable'
               ELSE N'Any'
           END AS TargetFramework,
           N'NotAvailable' AS EndpointDetectionStatus,
           ISNULL((
               SELECT COUNT(*) AS [Count], s.Version AS [Version], m.Id AS MachineId
               FROM dbo.Sessions s
               WHERE s.TenantId=m.TenantId AND s.MachineId=m.Id AND s.IsDeleted=0 AND s.Version IS NOT NULL
               GROUP BY s.Version
               FOR JSON PATH
           ), N'[]') AS RobotVersionsJson
    FROM dbo.Machines m
    WHERE m.TenantId=@P1
      AND m.IsDeleted=0
      AND (@P2 IS NULL OR m.Id=@P2)
      AND (@P3 IS NULL OR m.Id=@P3)
      AND (@P4 IS NULL OR m.[Key]=@P4)
      AND (@P5 IS NULL OR m.Name=@P5)
      AND (@P6 IS NULL OR m.Type=@P6)
      AND (@P7 IS NULL OR EXISTS (
          SELECT 1 FROM dbo.MachineOrganizationUnits mou
          WHERE mou.TenantId=m.TenantId AND mou.MachineId=m.Id
            AND mou.OrganizationUnitId=@P7 AND mou.IsDeleted=0
      ))
)
SELECT COUNT_BIG(*) AS total,
       ISNULL((
           SELECT f.LicenseKey,
                  f.Name,
                  f.Description,
                  f.[Type],
                  f.Scope,
                  f.NonProductionSlots,
                  f.UnattendedSlots,
                  f.HeadlessSlots,
                  f.TestAutomationSlots,
                  f.AutomationCloudSlots,
                  f.AutomationCloudTestAutomationSlots,
                  LOWER(CONVERT(nvarchar(36), f.[Key])) AS [Key],
                  f.EndpointDetectionStatus,
                  JSON_QUERY(f.RobotVersionsJson) AS RobotVersions,
                  f.AutomationType,
                  f.TargetFramework,
                  f.Id
           FROM filtered f
           ORDER BY f.Id ASC
           OFFSET @P8 ROWS FETCH NEXT @P9 ROWS ONLY
           FOR JSON PATH, INCLUDE_NULL_VALUES
       ), N'[]') AS items
FROM filtered;
