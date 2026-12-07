SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();
DECLARE @machines TABLE (Id bigint PRIMARY KEY);
DECLARE @folders TABLE (Id bigint PRIMARY KEY);
INSERT @machines(Id) SELECT DISTINCT v.Id FROM OPENJSON(@P2) WITH (Id bigint '$') v;
INSERT @folders(Id) SELECT DISTINCT v.Id FROM OPENJSON(@P3) WITH (Id bigint '$') v;

IF (SELECT COUNT(*) FROM @machines m JOIN dbo.Machines dm ON dm.Id=m.Id AND dm.TenantId=@P1 AND dm.IsDeleted=0) <> (SELECT COUNT(*) FROM @machines)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status;
    RETURN;
END;
IF (SELECT COUNT(*) FROM @folders f JOIN dbo.OrganizationUnits df ON df.Id=f.Id AND df.TenantId=@P1 AND df.IsDeleted=0 AND df.IsActive=1) <> (SELECT COUNT(*) FROM @folders)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(2 AS int) AS status;
    RETURN;
END;

INSERT dbo.MachineOrganizationUnits (TenantId, MachineId, OrganizationUnitId, IsDeleted, CreationTime, PropagateToSubFolders)
SELECT @P1, m.Id, f.Id, 0, @now, 1
FROM @machines m
CROSS JOIN @folders f
WHERE NOT EXISTS (
    SELECT 1 FROM dbo.MachineOrganizationUnits mou
    WHERE mou.TenantId=@P1 AND mou.MachineId=m.Id AND mou.OrganizationUnitId=f.Id AND mou.IsDeleted=0
);
COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;
