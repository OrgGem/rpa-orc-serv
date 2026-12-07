WITH filtered AS (
    SELECT s.Id,
           s.HostMachineName,
           s.MachineId,
           m.Name AS MachineName,
           CASE s.State
               WHEN 0 THEN N'Available'
               WHEN 1 THEN N'Busy'
               WHEN 2 THEN N'Disconnected'
               ELSE N'Unknown'
           END AS State,
           CONVERT(varchar(33), s.ReportingTime, 127) + 'Z' AS ReportingTime,
           CAST(NULL AS nvarchar(max)) AS Info,
           s.IsUnresponsive,
           CASE s.LicenseErrorCode
               WHEN 1 THEN N'NoLicense'
               WHEN 2 THEN N'LicenseExpired'
               WHEN 3 THEN N'LicenseUnregistered'
               WHEN 4 THEN N'NoAvailableLicenses'
               WHEN 5 THEN N'NotEnoughAvailableSlots'
               WHEN 6 THEN N'NotEnoughRuntimeLicenses'
               WHEN 7 THEN N'LicenseIsAlreadyInUse'
               WHEN 8 THEN N'InvalidRequest'
               WHEN 9 THEN N'SlotsExceedLicenseLimit'
               WHEN 10 THEN N'RuntimeDisabled'
               WHEN 11 THEN N'ExternalNotSupported'
               WHEN 12 THEN N'UsageExceedsLicenseLimit'
               WHEN 13 THEN N'LicenseNotCompatible'
               ELSE NULL
           END AS LicenseErrorCode,
           s.OrganizationUnitId,
           ou.DisplayName AS FolderName,
           CASE s.RobotSessionType WHEN 1 THEN N'Ephemeral' ELSE N'LongLived' END AS RobotSessionType,
           s.Version,
           CASE s.Source
               WHEN 0 THEN N'Assistant'
               WHEN 1 THEN N'StudioWeb'
               WHEN 2 THEN N'StudioDesktop'
               ELSE NULL
           END AS Source,
           CASE WHEN s.DebugModeExpirationDate IS NOT NULL
                THEN CONVERT(varchar(33), s.DebugModeExpirationDate, 127) + 'Z'
                ELSE NULL END AS DebugModeExpirationDate,
           LOWER(CONVERT(nvarchar(36), s.InstallationId)) AS InstallationId,
           CASE s.Platform
               WHEN 1 THEN N'Windows'
               WHEN 2 THEN N'Linux'
               WHEN 3 THEN N'OSX'
               ELSE N'Unknown'
           END AS Platform,
           s.EndpointDetection,
           s.ServiceUsername AS ServiceUserName
    FROM dbo.Sessions s
    LEFT JOIN dbo.Machines m ON m.Id=s.MachineId AND m.TenantId=s.TenantId
    LEFT JOIN dbo.OrganizationUnits ou ON ou.Id=s.OrganizationUnitId AND ou.TenantId=s.TenantId
    WHERE s.TenantId=@P1
      AND s.IsDeleted=0
      AND (@P2 IS NULL OR s.Id=@P2)
      AND (@P3 IS NULL OR s.MachineId=@P3)
      AND (@P4 IS NULL OR s.State=@P4)
      AND (@P5 IS NULL OR s.HostMachineName=@P5)
      AND (@P6 IS NULL OR s.OrganizationUnitId=@P6 OR EXISTS (
          SELECT 1 FROM dbo.MachineOrganizationUnits mou
          WHERE mou.TenantId=s.TenantId AND mou.MachineId=s.MachineId
            AND mou.OrganizationUnitId=@P6 AND mou.IsDeleted=0
      ))
)
SELECT COUNT_BIG(*) AS total,
       ISNULL((
           SELECT f.HostMachineName,
                  f.MachineId,
                  f.MachineName,
                  f.State,
                  f.ReportingTime,
                  f.Info,
                  f.IsUnresponsive,
                  f.LicenseErrorCode,
                  f.OrganizationUnitId,
                  f.FolderName,
                  f.RobotSessionType,
                  f.Version,
                  f.Source,
                  f.DebugModeExpirationDate,
                  f.InstallationId,
                  f.Platform,
                  f.EndpointDetection,
                  f.ServiceUserName,
                  f.Id
           FROM filtered f
           ORDER BY f.Id ASC
           OFFSET @P7 ROWS FETCH NEXT @P8 ROWS ONLY
           FOR JSON PATH, INCLUDE_NULL_VALUES
       ), N'[]') AS items
FROM filtered;
