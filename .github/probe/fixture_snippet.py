import os, subprocess, sys
path = r'C:\ghrm-probe-x'
os.makedirs(path, exist_ok=True)
open(os.path.join(path, 'file'), 'w').write('data')
class Failed(Exception): pass
script = (
    "$ErrorActionPreference = 'Stop'; $acl = Get-Acl -LiteralPath $env:GHRM_PATH; $acl.SetAccessRuleProtection($true, $false); "
    "foreach ($r in @($acl.Access)) { [void]$acl.RemoveAccessRuleSpecific($r) }; "
    "foreach ($sid in 'S-1-5-32-544', 'S-1-5-18') { $acl.AddAccessRule((New-Object System.Security.AccessControl.FileSystemAccessRule("
    "(New-Object System.Security.Principal.SecurityIdentifier $sid), 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow'))) }; "
    "Set-Acl -LiteralPath $env:GHRM_PATH -AclObject $acl; "
    "(Get-Acl -LiteralPath $env:GHRM_PATH).Access | ForEach-Object { $_.IdentityReference.Translate([System.Security.Principal.SecurityIdentifier]).Value }")
done = subprocess.run(["powershell", "-NoProfile", "-NonInteractive", "-Command", script],
                      env={**{k: v for k, v in os.environ.items() if k.upper() != "PSMODULEPATH"}, "GHRM_PATH": path}, capture_output=True, text=True)
if done.returncode != 0:
    raise Failed(f"fixture: could not protect {path}: {done.stderr.strip()[-1500:]}")
print('rc', done.returncode)
print('out', done.stdout)
print('err', done.stderr)

