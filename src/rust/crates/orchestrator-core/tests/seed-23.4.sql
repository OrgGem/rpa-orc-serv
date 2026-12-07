-- Synthetic tenant, two modern folders, an unattended process and its released version.
-- Run with the workspace SQL fixture helper on a schema-only clone.
IF DB_NAME() NOT LIKE N'Rust234Test[_]%' OR NOT EXISTS
   (SELECT 1 FROM sys.extended_properties WHERE class=0 AND name=N'RustPortTestOwner')
    THROW 50001, 'Expected a disposable Rust port test database.', 1;
SET XACT_ABORT ON;
SET QUOTED_IDENTIFIER ON;
SET ANSI_NULLS ON;
SET ANSI_WARNINGS ON;
SET ANSI_PADDING ON;
SET ARITHABORT ON;
SET CONCAT_NULL_YIELDS_NULL ON;
SET NUMERIC_ROUNDABORT OFF;
BEGIN TRANSACTION;
DECLARE @tenantKey nvarchar(36)='00000000-0000-4000-8000-000000000011';
DECLARE @accountKey nvarchar(36)='00000000-0000-4000-8000-000000000012';
DECLARE @releaseKey uniqueidentifier='00000000-0000-4000-8000-000000000031';
DECLARE @tenant int, @release bigint;
SELECT @tenant=Id FROM dbo.Tenants WHERE [Key]=@tenantKey;
IF @tenant IS NULL
BEGIN
    INSERT dbo.Tenants ([Key],AccountId,TenancyName,Name,IsActive,IsDeleted,CreationTime)
    VALUES (@tenantKey,@accountKey,N'RustTest',N'Rust test tenant',1,0,GETUTCDATE());
    SET @tenant=CONVERT(int,SCOPE_IDENTITY());
END;
SET IDENTITY_INSERT dbo.OrganizationUnits ON;
INSERT dbo.OrganizationUnits (Id,TenantId,[Key],Code,DisplayName,FullyQualifiedName,ProvisionType,PermissionModel,
                             CreationTime,IsDeleted,IsActive)
SELECT f.Id,@tenant,f.[Key],f.Code,f.Name,f.Name,1,1,GETUTCDATE(),0,1
FROM (VALUES
    (1,'00000000-0000-4000-8000-000000000021','00001',N'Shared'),
    (2,'00000000-0000-4000-8000-000000000022','00002',N'Other')
) f(Id,[Key],Code,Name)
WHERE NOT EXISTS (SELECT 1 FROM dbo.OrganizationUnits o WHERE o.Id=f.Id);
SET IDENTITY_INSERT dbo.OrganizationUnits OFF;
SELECT @release=Id FROM dbo.Releases WHERE [Key]=@releaseKey AND TenantId=@tenant AND OrganizationUnitId=1;
IF @release IS NULL
BEGIN
    INSERT dbo.Releases (TenantId,OrganizationUnitId,[Key],Name,ProcessKey,Unattended,AllowMultiInstance,
                         IsDeleted,CreationTime,ProcessType,RequiresUserInteraction,IsAttended)
    VALUES (@tenant,1,@releaseKey,N'Rust test process',N'Rust.Test.Package',1,1,0,GETUTCDATE(),1,0,0);
    SET @release=CONVERT(bigint,SCOPE_IDENTITY());
END;
IF NOT EXISTS (SELECT 1 FROM dbo.ReleaseVersions WHERE ReleaseId=@release AND IsDeleted=0)
    INSERT dbo.ReleaseVersions (ReleaseId,VersionNumber,IsDeleted,CreationTime)
    VALUES (@release,N'1.0.0',0,GETUTCDATE());
COMMIT TRANSACTION;
