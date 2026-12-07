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
            (N'Jobs.View'),(N'Jobs.Create'),(N'Jobs.Edit'),
            (N'Processes.View'),(N'Processes.Create'),(N'Processes.Edit'),(N'Processes.Delete'),
            (N'FolderPackages.View'),(N'FolderPackages.Create'),(N'FolderPackages.Edit'),(N'FolderPackages.Delete'),
            (N'Queues.View'),(N'Queues.Create'),(N'Queues.Edit'),(N'Queues.Delete'),
            (N'Transactions.Create'),(N'Transactions.View'),(N'Transactions.Edit'),(N'Transactions.Delete'),
            (N'Logs.View'),(N'Logs.Create'),
            (N'Robots.View'),
            (N'Folders.View'),(N'SubFolders.View'),(N'SubFolders.Create'),(N'SubFolders.Edit'),(N'SubFolders.Delete'),
            (N'Schedules.View'),(N'Schedules.Create'),(N'Schedules.Edit'),(N'Schedules.Delete')) n(Name)
WHERE NOT EXISTS (SELECT 1 FROM dbo.Permissions p WHERE p.TenantId=@tenant AND p.RoleId=@role AND p.Name=n.Name);

DECLARE @tenantRole int=(SELECT Id FROM dbo.Roles WHERE TenantId=@tenant AND NormalizedName=N'RUSTPORTTENANT');
IF @tenantRole IS NULL
BEGIN
    INSERT dbo.Roles(TenantId,NormalizedName,Name,DisplayName,IsStatic,IsDefault,IsDeleted,CreationTime,Type)
    VALUES(@tenant,N'RUSTPORTTENANT',N'RustPortTenant',N'Rust port tenant fixture',0,0,0,GETUTCDATE(),1);
    SET @tenantRole=CONVERT(int,SCOPE_IDENTITY());
END;
IF NOT EXISTS (SELECT 1 FROM dbo.UserRoles WHERE TenantId=@tenant AND UserId=@app AND RoleId=@tenantRole)
    INSERT dbo.UserRoles(TenantId,UserId,RoleId,CreationTime) VALUES(@tenant,@app,@tenantRole,GETUTCDATE());
INSERT dbo.Permissions(TenantId,Name,IsGranted,CreationTime,RoleId,Discriminator)
SELECT @tenant,n.Name,1,GETUTCDATE(),@tenantRole,N'RolePermissionSetting' FROM
    (VALUES (N'Machines.View'),(N'Machines.Create'),(N'Machines.Edit'),(N'Machines.Delete'),
            (N'Packages.View'),(N'Packages.Create'),(N'Packages.Edit'),(N'Packages.Delete'),
            (N'Libraries.View'),(N'Libraries.Create'),(N'Libraries.Delete'),
            (N'Logs.View'),(N'Logs.Create'),
            (N'Robots.View'),(N'Robots.Delete'),
            (N'Units.View'),(N'Units.Create'),(N'Units.Edit'),(N'Units.Delete'),
            (N'Users.View'),(N'Users.Create'),(N'Users.Edit'),(N'Users.Delete'),
            (N'Roles.View'),(N'Roles.Create'),(N'Roles.Edit'),(N'Roles.Delete'),
            (N'Settings.View'),(N'Settings.Edit'),(N'Tenants.Edit'),
            (N'CredentialStores.View'),(N'CredentialStores.Create'),(N'CredentialStores.Edit'),(N'CredentialStores.Delete'),
            (N'Schedules.View'),(N'Schedules.Create'),(N'Schedules.Edit'),(N'Schedules.Delete')) n(Name)
WHERE NOT EXISTS (SELECT 1 FROM dbo.Permissions p WHERE p.TenantId=@tenant AND p.RoleId=@tenantRole AND p.Name=n.Name);

-- Seed port-admin user and Administrators group membership proving group + ancestor inheritance
DECLARE @partIntId int=(SELECT TOP (1) Id FROM [identity].Partitions WHERE GlobalId='00000000-0000-4000-8000-000000000011');
DECLARE @adminGrpKey uniqueidentifier='35551807-06B1-4CDA-90A1-2FB84851EEE7';
DECLARE @adminUserKey uniqueidentifier='420b6c7e-99d3-47cf-927a-38e2f9782816';
IF @partIntId IS NOT NULL
BEGIN
    IF NOT EXISTS (SELECT 1 FROM [identity].Groups WHERE Id=@adminGrpKey AND PartitionId=@partIntId)
        INSERT [identity].Groups (Id, PartitionId, Name, CreationTime, IsDeleted)
        VALUES (@adminGrpKey, @partIntId, N'Administrators', SYSUTCDATETIME(), 0);
    IF NOT EXISTS (SELECT 1 FROM [identity].UserGroups WHERE UserId=@adminUserKey AND GroupId=@adminGrpKey AND PartitionId=@partIntId)
        INSERT [identity].UserGroups (UserId, GroupId, PartitionId)
        VALUES (@adminUserKey, @adminGrpKey, @partIntId);
END;

DECLARE @adminGrpId bigint=(SELECT Id FROM dbo.Users WHERE TenantId=@tenant AND [Key]=@adminGrpKey);
IF @adminGrpId IS NULL
BEGIN
    INSERT dbo.Users(TenantId,Type,[Key],Name,Surname,EmailAddress,NormalizedEmailAddress,
        UserName,NormalizedUserName,Password,IsEmailConfirmed,IsActive,IsDeleted,CreationTime)
    VALUES(@tenant,3,@adminGrpKey,N'Administrators',N'',N'',N'',N'administrators',N'ADMINISTRATORS',
        N'',1,1,0,GETUTCDATE());
    SET @adminGrpId=CONVERT(bigint,SCOPE_IDENTITY());
END;
IF NOT EXISTS (SELECT 1 FROM dbo.UserOrganizationUnits WHERE TenantId=@tenant AND UserId=@adminGrpId AND OrganizationUnitId=1 AND RoleId=@role)
    INSERT dbo.UserOrganizationUnits(TenantId,UserId,OrganizationUnitId,RoleId,IsDeleted,CreationTime,Discriminator)
    VALUES(@tenant,@adminGrpId,1,@role,0,GETUTCDATE(),N'UiUserOrganizationUnitRole');
IF NOT EXISTS (SELECT 1 FROM dbo.UserRoles WHERE TenantId=@tenant AND UserId=@adminGrpId AND RoleId=@tenantRole)
    INSERT dbo.UserRoles(TenantId,UserId,RoleId,CreationTime) VALUES(@tenant,@adminGrpId,@tenantRole,GETUTCDATE());

DECLARE @adminUserId bigint=(SELECT Id FROM dbo.Users WHERE TenantId=@tenant AND [Key]=@adminUserKey);
IF @adminUserId IS NULL
BEGIN
    INSERT dbo.Users(TenantId,Type,[Key],Name,Surname,EmailAddress,NormalizedEmailAddress,
        UserName,NormalizedUserName,Password,IsEmailConfirmed,IsActive,IsDeleted,CreationTime)
    VALUES(@tenant,2,@adminUserKey,N'Port',N'Admin',N'port-admin@example.test',N'PORT-ADMIN@EXAMPLE.TEST',
        N'port-admin',N'PORT-ADMIN',N'',1,1,0,GETUTCDATE());
END;
COMMIT;
