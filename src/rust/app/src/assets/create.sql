SET NOCOUNT ON;
DECLARE @now datetime=GETUTCDATE(), @id bigint;
INSERT dbo.Assets ([Key],Name,TenantId,CanBeDeleted,ValueScope,ValueType,OrganizationUnitId,Description,IsDeleted,CreationTime,Encrypted)
VALUES (@P3,@P4,@P1,1,0,@P5,@P2,@P7,0,@now,0);
SET @id=CONVERT(bigint,SCOPE_IDENTITY());
INSERT dbo.AssetValues (AssetId,Value,IsDeleted,CreationTime) VALUES (@id,@P6,0,@now);
INSERT dbo.AssetOrganizationUnits (TenantId,Name,OrganizationUnitId,AssetId,IsDeleted,CreationTime)
VALUES (@P1,UPPER(@P4 COLLATE Latin1_General_100_CI_AS_SC),@P2,@id,0,@now);
SELECT @id AS id;
