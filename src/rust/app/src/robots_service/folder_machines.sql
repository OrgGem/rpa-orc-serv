SELECT DISTINCT m.LicenseKey
FROM dbo.Machines m
JOIN dbo.MachineOrganizationUnits mou
  ON mou.MachineId=m.Id AND mou.TenantId=m.TenantId AND mou.IsDeleted=0
WHERE m.TenantId=@P1 AND m.IsDeleted=0 AND mou.OrganizationUnitId=@P2;
