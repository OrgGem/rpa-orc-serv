SET NOCOUNT ON;
DECLARE @assets TABLE (Id bigint PRIMARY KEY);
DECLARE @add TABLE (Id bigint PRIMARY KEY);
DECLARE @remove TABLE (Id bigint PRIMARY KEY);
DECLARE @selected TABLE (Id bigint PRIMARY KEY, EntityKey uniqueidentifier, Name nvarchar(256),
                         CanBeDeleted bit, ValueScope int, ValueType int, Encrypted bit);
DECLARE @changes TABLE (sequence bigint IDENTITY PRIMARY KEY, action varchar(32), assetKey uniqueidentifier, folderKey uniqueidentifier);
DECLARE @linked TABLE (AssetId bigint, FolderId bigint);
DECLARE @unlinked TABLE (AssetId bigint, FolderId bigint);
DECLARE @orphan TABLE (Id bigint PRIMARY KEY);
DECLARE @now datetime=GETUTCDATE();

INSERT @assets SELECT Id FROM OPENJSON(@P3) WITH (Id bigint '$');
INSERT @add SELECT Id FROM OPENJSON(@P4) WITH (Id bigint '$');
INSERT @remove SELECT Id FROM OPENJSON(@P5) WITH (Id bigint '$');

-- Lock the entities and source links before inspecting their remaining links. All native shares
-- for the same entity serialize on its dbo.Assets row, including shares from different folders.
INSERT @selected
SELECT a.Id,a.[Key],src.Name,a.CanBeDeleted,a.ValueScope,a.ValueType,a.Encrypted
FROM @assets requested JOIN dbo.Assets a WITH (UPDLOCK,HOLDLOCK) ON a.Id=requested.Id
JOIN dbo.AssetOrganizationUnits src WITH (UPDLOCK,HOLDLOCK)
  ON src.AssetId=a.Id AND src.OrganizationUnitId=@P2 AND src.TenantId=@P1 AND src.IsDeleted=0
WHERE a.TenantId=@P1 AND a.IsDeleted=0;
IF (SELECT COUNT(*) FROM @assets)<>(SELECT COUNT(*) FROM @selected)
BEGIN SELECT 'missing' AS action; RETURN; END;
IF @P6=1 AND EXISTS (SELECT 1 FROM @selected WHERE CanBeDeleted=0)
BEGIN SELECT 'protected' AS action; RETURN; END;
IF EXISTS (SELECT 1 FROM @selected WHERE ValueScope<>0 OR ValueType NOT IN (2,3,4) OR Encrypted<>0)
BEGIN SELECT 'unsupported' AS action; RETURN; END;
IF EXISTS (SELECT 1 FROM dbo.AssetValues v WITH (UPDLOCK,HOLDLOCK) JOIN @selected a ON a.Id=v.AssetId
           WHERE v.IsDeleted=0 AND (v.RobotId IS NOT NULL OR v.UserId IS NOT NULL OR v.MachineId IS NOT NULL
                                     OR v.ReleaseId IS NOT NULL OR v.CredentialStoreId IS NOT NULL OR v.ExternalName IS NOT NULL))
BEGIN SELECT 'conflict' AS action; RETURN; END;

DECLARE @folders TABLE (Id bigint PRIMARY KEY, [Key] uniqueidentifier, ProvisionType int);
INSERT @folders SELECT f.Id,f.[Key],f.ProvisionType FROM dbo.OrganizationUnits f WITH (HOLDLOCK)
WHERE f.TenantId=@P1 AND f.IsDeleted=0 AND f.IsActive=1
  AND (f.Id=@P2 OR f.Id IN (SELECT Id FROM @add UNION SELECT Id FROM @remove));
IF EXISTS (SELECT Id FROM @add UNION SELECT Id FROM @remove EXCEPT SELECT Id FROM @folders)
BEGIN SELECT 'missing' AS action; RETURN; END;
IF EXISTS (SELECT 1 FROM @folders WHERE ProvisionType<>1)
BEGIN SELECT 'conflict' AS action; RETURN; END;
IF EXISTS (
    SELECT 1 FROM @selected a CROSS JOIN @add f
    JOIN dbo.AssetOrganizationUnits l ON l.TenantId=@P1 AND l.OrganizationUnitId=f.Id AND l.IsDeleted=0
    WHERE l.Name=a.Name AND l.AssetId<>a.Id
) BEGIN SELECT 'conflict' AS action; RETURN; END;

INSERT dbo.AssetOrganizationUnits (TenantId,Name,OrganizationUnitId,AssetId,IsDeleted,CreationTime)
OUTPUT inserted.AssetId,inserted.OrganizationUnitId INTO @linked
SELECT @P1,a.Name,f.Id,a.Id,0,@now FROM @selected a CROSS JOIN @add f
WHERE NOT EXISTS (SELECT 1 FROM dbo.AssetOrganizationUnits l WITH (UPDLOCK,HOLDLOCK)
                  WHERE l.TenantId=@P1 AND l.OrganizationUnitId=f.Id AND l.AssetId=a.Id AND l.IsDeleted=0);
INSERT @changes (action,assetKey,folderKey)
SELECT 'entity.linked',a.EntityKey,f.[Key] FROM @linked l JOIN @selected a ON a.Id=l.AssetId JOIN @folders f ON f.Id=l.FolderId;

UPDATE l SET IsDeleted=1,DeletionTime=@now
OUTPUT deleted.AssetId,deleted.OrganizationUnitId INTO @unlinked
FROM dbo.AssetOrganizationUnits l JOIN @selected a ON a.Id=l.AssetId JOIN @remove f ON f.Id=l.OrganizationUnitId
WHERE l.TenantId=@P1 AND l.IsDeleted=0;
INSERT @changes (action,assetKey,folderKey)
SELECT 'entity.unlinked',a.EntityKey,f.[Key] FROM @unlinked l JOIN @selected a ON a.Id=l.AssetId JOIN @folders f ON f.Id=l.FolderId;

INSERT @orphan SELECT a.Id FROM @selected a
WHERE NOT EXISTS (SELECT 1 FROM dbo.AssetOrganizationUnits l WITH (UPDLOCK,HOLDLOCK)
                  WHERE l.TenantId=@P1 AND l.AssetId=a.Id AND l.IsDeleted=0);
IF EXISTS (SELECT 1 FROM @orphan o JOIN @selected a ON a.Id=o.Id WHERE a.CanBeDeleted=0)
BEGIN SELECT 'conflict' AS action; RETURN; END;
UPDATE v SET IsDeleted=1,DeletionTime=@now
FROM dbo.AssetValues v JOIN @orphan o ON o.Id=v.AssetId WHERE v.IsDeleted=0;
UPDATE a SET IsDeleted=1,DeletionTime=@now
FROM dbo.Assets a JOIN @orphan o ON o.Id=a.Id WHERE a.TenantId=@P1 AND a.IsDeleted=0;
INSERT @changes (action,assetKey,folderKey)
SELECT 'entity.deleted',a.EntityKey,NULL FROM @selected a JOIN @orphan o ON o.Id=a.Id;
IF @P6=1
    DELETE c FROM @changes c JOIN @selected a ON a.EntityKey=c.assetKey JOIN @orphan o ON o.Id=a.Id
    WHERE c.action='entity.unlinked';
SELECT action,assetKey,folderKey FROM @changes ORDER BY sequence;
