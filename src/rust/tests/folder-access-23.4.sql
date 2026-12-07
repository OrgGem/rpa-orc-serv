-- Give the synthetic external application an explicit folder role in the two test folders.
IF DB_NAME() NOT LIKE N'Rust234Test[_]%' OR NOT EXISTS
   (SELECT 1 FROM sys.extended_properties WHERE class=0 AND name=N'RustPortTestOwner')
    THROW 50001, 'This seed requires a marked disposable database.', 1;
SET XACT_ABORT ON;
SET QUOTED_IDENTIFIER ON;
SET ANSI_NULLS ON;
SET ANSI_WARNINGS ON;
SET ANSI_PADDING ON;
SET ARITHABORT ON;
SET CONCAT_NULL_YIELDS_NULL ON;
SET NUMERIC_ROUNDABORT OFF;
BEGIN TRANSACTION;
DECLARE @tenant int=(SELECT Id FROM dbo.Tenants WHERE [Key]=N'00000000-0000-4000-8000-000000000011');
IF @tenant IS NULL THROW 50002,'Load the Jobs tenant/folder fixture first.',1;
DECLARE @app bigint=(SELECT Id FROM dbo.Users WHERE TenantId=@tenant AND ExternalClientId=N'port-test');
IF @app IS NULL
BEGIN
    INSERT dbo.Users(TenantId,Type,[Key],ExternalClientId,Name,Surname,EmailAddress,NormalizedEmailAddress,
        UserName,NormalizedUserName,Password,IsEmailConfirmed,IsActive,IsDeleted,CreationTime)
    VALUES(@tenant,5,'00000000-0000-4000-8000-000000000041',N'port-test',N'Rust port',N'Fixture',
        N'port-test@example.invalid',N'PORT-TEST@EXAMPLE.INVALID',N'port-test',N'PORT-TEST',
        N'!',1,1,0,GETUTCDATE());
    SET @app=CONVERT(bigint,SCOPE_IDENTITY());
END;
DECLARE @role int=(SELECT Id FROM dbo.Roles WHERE TenantId=@tenant AND NormalizedName=N'RUSTPORTFOLDER');
IF @role IS NULL
BEGIN
    INSERT dbo.Roles(TenantId,NormalizedName,Name,DisplayName,IsStatic,IsDefault,IsDeleted,CreationTime,Type)
    VALUES(@tenant,N'RUSTPORTFOLDER',N'RustPortFolder',N'Rust port folder fixture',0,0,0,GETUTCDATE(),2);
    SET @role=CONVERT(int,SCOPE_IDENTITY());
END;
INSERT dbo.UserOrganizationUnits(TenantId,UserId,OrganizationUnitId,RoleId,IsDeleted,CreationTime)
SELECT @tenant,@app,f.Id,@role,0,GETUTCDATE() FROM dbo.OrganizationUnits f
WHERE f.TenantId=@tenant AND f.Id IN (1,2) AND NOT EXISTS
    (SELECT 1 FROM dbo.UserOrganizationUnits a WHERE a.TenantId=@tenant AND a.OrganizationUnitId=f.Id AND a.UserId=@app AND a.RoleId=@role);
INSERT dbo.Permissions(TenantId,Name,IsGranted,CreationTime,RoleId,Discriminator)
SELECT @tenant,n.Name,1,GETUTCDATE(),@role,N'RolePermissionSetting' FROM
    (VALUES (N'Assets.View'),(N'Assets.Create'),(N'Assets.Edit'),(N'Assets.Delete'),
            (N'Jobs.View'),(N'Jobs.Create'),(N'Jobs.Edit'),(N'Processes.View'),
            (N'Queues.View'),(N'Transactions.Create'),(N'Transactions.View')) n(Name)
WHERE NOT EXISTS (SELECT 1 FROM dbo.Permissions p WHERE p.TenantId=@tenant AND p.RoleId=@role AND p.Name=n.Name);
COMMIT;
