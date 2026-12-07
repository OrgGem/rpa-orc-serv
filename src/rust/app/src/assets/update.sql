SET NOCOUNT ON;
DECLARE @key uniqueidentifier,@scope int,@kind int,@encrypted bit,@canDelete bit,@oldName nvarchar(256),
        @oldDescription nvarchar(250),@oldValue nvarchar(max),@valueId bigint,@now datetime=GETUTCDATE();
SELECT @key=a.[Key],@scope=a.ValueScope,@kind=a.ValueType,@encrypted=a.Encrypted,@canDelete=a.CanBeDeleted,
       @oldName=a.Name,@oldDescription=a.Description
FROM dbo.Assets a WITH (UPDLOCK,HOLDLOCK) JOIN dbo.AssetOrganizationUnits l WITH (UPDLOCK,HOLDLOCK)
  ON l.AssetId=a.Id AND l.TenantId=a.TenantId AND l.IsDeleted=0
WHERE a.Id=@P3 AND a.TenantId=@P1 AND l.OrganizationUnitId=@P2 AND a.IsDeleted=0;
IF @key IS NULL BEGIN SELECT 'missing' AS action; RETURN; END;
IF @canDelete=0 BEGIN SELECT 'protected' AS action; RETURN; END;
IF @kind<>@P5 OR @scope<>0 OR @encrypted=1 OR @kind NOT IN (2,3,4) OR EXISTS (
    SELECT 1 FROM dbo.AssetValues WITH (UPDLOCK,HOLDLOCK) WHERE AssetId=@P3 AND IsDeleted=0
      AND (RobotId IS NOT NULL OR MachineId IS NOT NULL OR ReleaseId IS NOT NULL OR UserId IS NOT NULL
           OR CredentialStoreId IS NOT NULL OR ExternalName IS NOT NULL))
BEGIN SELECT 'unsupported' AS action; RETURN; END;
IF EXISTS (SELECT 1 FROM dbo.AssetTags atag JOIN dbo.Tags tag ON tag.Id=atag.TagId
           WHERE atag.AssetId=@P3 AND tag.TenantId=@P1 AND tag.IsDeleted=0)
BEGIN SELECT 'unsupported' AS action; RETURN; END;
SELECT @valueId=Id,@oldValue=Value FROM dbo.AssetValues WITH (UPDLOCK,HOLDLOCK) WHERE AssetId=@P3 AND IsDeleted=0;
IF @@ROWCOUNT>1 BEGIN SELECT 'unsupported' AS action; RETURN; END;
IF @valueId IS NOT NULL AND NOT EXISTS (
    SELECT CONVERT(varbinary(max),@oldName),CONVERT(varbinary(max),@oldDescription),CONVERT(varbinary(max),@oldValue)
    EXCEPT SELECT CONVERT(varbinary(max),@P4),CONVERT(varbinary(max),@P7),CONVERT(varbinary(max),@P6))
BEGIN SELECT 'unchanged' AS action; RETURN; END;
UPDATE dbo.Assets SET Name=@P4,Description=@P7,LastModificationTime=@now WHERE Id=@P3 AND TenantId=@P1;
UPDATE dbo.AssetOrganizationUnits SET Name=UPPER(@P4 COLLATE Latin1_General_100_CI_AS_SC)
WHERE AssetId=@P3 AND TenantId=@P1 AND IsDeleted=0;
IF @valueId IS NULL
    INSERT dbo.AssetValues (AssetId,Value,IsDeleted,CreationTime) VALUES (@P3,@P6,0,@now);
ELSE
    UPDATE dbo.AssetValues SET Value=@P6,LastModificationTime=@now WHERE Id=@valueId;
SELECT 'entity.updated' AS action,@key AS assetKey;
