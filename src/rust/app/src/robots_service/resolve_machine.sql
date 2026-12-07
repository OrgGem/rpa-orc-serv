SELECT TOP (1)
       m.Id AS MachineId,
       m.[Key] AS MachineKey,
       m.LicenseKey,
       mv.Id AS MachineVersionId,
       m.Name AS MachineName,
       m.TenantId,
       t.[Key] AS TenantKey,
       m.Type AS MachineType,
       m.Scope AS MachineScope,
       m.UnattendedSlots,
       m.NonProductionSlots,
       m.HeadlessSlots,
       m.TestAutomationSlots,
       m.AutomationType,
       m.TargetFramework
FROM dbo.Machines m
JOIN dbo.Tenants t ON t.Id=m.TenantId AND t.IsActive=1 AND t.IsDeleted=0
OUTER APPLY (
    SELECT TOP (1) v.Id
    FROM dbo.MachineVersions v
    WHERE v.MachineId=m.Id AND v.TenantId=m.TenantId AND v.IsDeleted=0 AND v.IsActive=1
    ORDER BY v.Id DESC
) mv
WHERE m.IsDeleted=0
  AND (
      (@P1 IS NOT NULL AND (
          m.LicenseKey=@P1
          OR EXISTS (
              SELECT 1 FROM dbo.MachineVersions v2
              WHERE v2.MachineId=m.Id AND v2.TenantId=m.TenantId
                AND v2.LicenseKey=@P1 AND v2.IsDeleted=0 AND v2.IsActive=1
          )
      ))
      OR (@P2 IS NOT NULL AND @P3 IS NOT NULL AND t.[Key]=CONVERT(nvarchar(36),@P2) AND m.[Key]=@P3)
  );
