-- Create a background Robot Account in the marked lab database. The caller supplies @machine.
IF DB_NAME() NOT LIKE N'Rust234Test[_]%' OR NOT EXISTS
   (SELECT 1 FROM sys.extended_properties WHERE class=0 AND name=N'RustPortTestOwner')
    THROW 50001, 'A marked disposable database is required.', 1;
SET XACT_ABORT ON;
SET QUOTED_IDENTIFIER ON;
SET ANSI_NULLS ON;
SET ANSI_WARNINGS ON;
SET ANSI_PADDING ON;
SET ARITHABORT ON;
SET CONCAT_NULL_YIELDS_NULL ON;
SET NUMERIC_ROUNDABORT OFF;
BEGIN TRANSACTION;
DECLARE @tenant int, @user bigint, @robot bigint, @role int, @store bigint;
DECLARE @name nvarchar(64)=CONCAT(N'LabBackgroundRobot-',@machine), @now datetime=GETUTCDATE();
SELECT @tenant=m.TenantId FROM dbo.Machines m
JOIN dbo.MachineOrganizationUnits a ON a.TenantId=m.TenantId AND a.MachineId=m.Id AND a.IsDeleted=0
JOIN dbo.OrganizationUnits f ON f.TenantId=m.TenantId AND f.Id=a.OrganizationUnitId AND f.IsDeleted=0
WHERE m.Id=@machine AND f.Id=@folder AND f.IsActive=1 AND m.IsDeleted=0;
IF @tenant IS NULL THROW 50002, 'Machine must be assigned to the test folder first.', 1;

SELECT @user=Id FROM dbo.Users WITH (UPDLOCK,HOLDLOCK) WHERE TenantId=@tenant AND NormalizedUserName=UPPER(@name);
IF @user IS NOT NULL THROW 50003, 'Robot Account name already exists.', 1;
INSERT dbo.Users(TenantId,Type,[Key],Name,Surname,EmailAddress,NormalizedEmailAddress,UserName,NormalizedUserName,Password,IsEmailConfirmed,IsActive,IsDeleted,CreationTime)
VALUES(@tenant,1,NEWID(),@name,N'Lab',CONCAT(@name,'@example.invalid'),UPPER(CONCAT(@name,'@example.invalid')),@name,UPPER(@name),N'!',0,1,0,@now);
SET @user=SCOPE_IDENTITY();
SELECT @role=Id FROM dbo.Roles WITH (UPDLOCK,HOLDLOCK) WHERE NormalizedName=N'LABBACKGROUNDROBOT' AND TenantId=@tenant AND IsDeleted=0 AND Type=2;
IF @role IS NULL BEGIN
    INSERT dbo.Roles(TenantId,NormalizedName,Name,DisplayName,IsStatic,IsDefault,IsDeleted,CreationTime,Type)
    VALUES(@tenant,N'LABBACKGROUNDROBOT',N'LabBackgroundRobot',N'Lab background execution',0,0,0,@now,2);
    SET @role=SCOPE_IDENTITY();
    INSERT dbo.Permissions(TenantId,Name,IsGranted,CreationTime,RoleId,Discriminator)
    SELECT @tenant,p.Name,1,@now,@role,N'RolePermissionSetting' FROM
        (VALUES (N'FolderPackages.View'),(N'Processes.View'),(N'Logs.Create')) p(Name);
END;
INSERT dbo.UserOrganizationUnits(TenantId,UserId,OrganizationUnitId,RoleId,IsDeleted,CreationTime)
VALUES(@tenant,@user,@folder,@role,0,@now);
INSERT dbo.Robots(TenantId,[Key],Name,UserName,NormalizedUserName,Type,HostingType,ProvisionType,UserId,Enabled,IsDeleted,CreationTime)
VALUES(@tenant,NEWID(),@name,@name,UPPER(@name),2,1,1,@user,1,0,@now);
SET @robot=SCOPE_IDENTITY();
SELECT TOP(1) @store=Id FROM dbo.CredentialStores WHERE TenantId=@tenant AND Type=N'Database' AND IsDeleted=0 ORDER BY Id;
IF @store IS NULL BEGIN
    INSERT dbo.CredentialStores(TenantId,Name,Type,IsDeleted,CreationTime) VALUES(@tenant,N'Lab database',N'Database',0,@now);
    SET @store=SCOPE_IDENTITY();
END;
INSERT dbo.RobotCredentials(RobotId,TenantId,CredentialStoreId,Type,IsDeleted,CreationTime)
VALUES(@robot,@tenant,@store,4,0,@now);
INSERT dbo.MachineRobots(MachineId,RobotId,TenantId,OrganizationUnitId,IsDeleted,CreationTime)
VALUES(@machine,@robot,@tenant,@folder,0,@now);
COMMIT;
