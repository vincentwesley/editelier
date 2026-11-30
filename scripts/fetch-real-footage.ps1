# Downloads a small, pinned set of CC BY real-footage stills into test-media/real/ (gitignored) for
# look tuning (`cargo test -p editelier-render --test render -- --ignored look_contact_sheets`).
# DEV ONLY, never shipped or committed. Run via `cargo xtask fetch-media --real`. Sequential, one
# file at a time, skips files already present with the right hash. Credits: test-media/SOURCES.md.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$tos = 'https://media.xiph.org/tearsofsteel/tearsofsteel-1080-png'
$nf = 'http://download.opencontent.netflix.com.s3.amazonaws.com'
# name, url, sha256 (Tears of Steel: from the mirror's SHA256SUMS.txt; Netflix: pinned on first fetch).
$files = @(
    @('tos-01200-neon-console.png', "$tos/graded_edit_final_01200.png", '9e59bfe66753172ba408e4fbc14f2a57e687ff244bdbd59e1f0838b95e4019f8'),
    @('tos-02800-night-city.png', "$tos/graded_edit_final_02800.png", 'cd45382272b506e913d126c4c8bcf369d37cd14b3b17366a2af973c83fe46f47'),
    @('tos-04400-lamp-interior.png', "$tos/graded_edit_final_04400.png", '38ef67935425806cdf0354a9b933ec16463207a99f21adf85677508672e27994'),
    @('tos-06000-tungsten-faces.png', "$tos/graded_edit_final_06000.png", 'd47c94d16b97d2a01bbe98a8c8c0e84f34dfea5946b25d0d0c4d15233cf73aef'),
    @('tos-07600-skin-closeup.png', "$tos/graded_edit_final_07600.png", 'b33090b883cf064c42cece47175a904541ff41e5ec35d2ea51247cb6f6888f2d'),
    @('tos-08400-canal-daylight.png', "$tos/graded_edit_final_08400.png", 'e9e313b282a3436477edb46a1aea3fcba66de81976d4a96315dba1f3678c82c8'),
    @('tos-09200-skin-exterior.png', "$tos/graded_edit_final_09200.png", '64365f4cd32d9faf95d906239958aaf6e102592eb1c06d802c8e19a43cd0b2c1'),
    @('tos-11600-bright-sky.png', "$tos/graded_edit_final_11600.png", '570dba23ae3ce0e7e38ab11cf5e76da4268fe19ba133d236e6959a5424761212'),
    @('tos-13200-vfx-warm.png', "$tos/graded_edit_final_13200.png", '35e5297915025c3b549262a642db6ac256552e5a9bd8a2b14f7a03e0e8d3bd39'),
    # Netflix Open Content, 16-bit P3-D65 PQ TIFFs (~50 MB each), from Netflix's own bucket only.
    @('nf-chimera-00719-daylight-trail.tif', "$nf/Chimera/tif_DCI4k2398p/Chimera_DCI4k2398p_HDR_P3PQ_00719.tif", 'b5ce23513cc0c7287fdbad497f8442fb286769dc418322bf73c4a64318e7c0c1'),
    @('nf-chimera-01798-bar-tungsten.tif', "$nf/Chimera/tif_DCI4k5994p/Chimera_DCI4k5994p_HDR_P3PQ_001798.tif", 'ed4e9a25d61ab080c852b273259c870c904a43816696a96d8b24416995033f17'),
    @('nf-chimera-07792-dinner-closeup.tif', "$nf/Chimera/tif_DCI4k5994p/Chimera_DCI4k5994p_HDR_P3PQ_007792.tif", 'e489da4870fe024d0ce0d310d8557bf51ba1df9edfa5747d64408b07b86d01b0'),
    @('nf-meridian-15584-night-car.tif', "$nf/Meridian/tiffs/Meridian_UHD4k5994p_HDR_P3PQ_15584.tif", 'a7a8414c2e35e122be5851e38031cbbc36dad337c777811938bab69c56147efa'),
    # People-free Chimera frames (landing-page screenshots may show these; no people in tracked files).
    @('nf-chimera-01319-wind-sculpture.tif', "$nf/Chimera/tif_DCI4k2398p/Chimera_DCI4k2398p_HDR_P3PQ_01319.tif", '1a744af68115f4fd8d03a86b8d5ac651d301e80f7ed7d0628a0cc4ad8c5d3fa3'),
    @('nf-chimera-71329-hills-city.tif', "$nf/Chimera/tif_DCI4k5994p/Chimera_DCI4k5994p_HDR_P3PQ_071329.tif", 'a92a5fd9bfb74713e9c12280fc59416901da93b4fc00ac5dce6a8f3d460befba'),
    @('nf-chimera-89310-planets.tif', "$nf/Chimera/tif_DCI4k5994p/Chimera_DCI4k5994p_HDR_P3PQ_089310.tif", 'a317b8579e9204ec37db23a5ff1a3b05d5b65e30ffa0c475e9babd4e8914d44f'),
    @('nf-chimera-96496-canyon.tif', "$nf/Chimera/tif_DCI4k5994p/Chimera_DCI4k5994p_HDR_P3PQ_096496.tif", 'c9a16b37ed15d191de2d76589baf317f2c876385dc885def8351fa6e248aa7ee')
)

$dest = Join-Path (Split-Path -Parent $PSScriptRoot) 'test-media\real'
New-Item -ItemType Directory -Force $dest | Out-Null
foreach ($f in $files) {
    $name, $url, $sha = $f
    $out = Join-Path $dest $name
    if ((Test-Path $out) -and (Get-FileHash $out -Algorithm SHA256).Hash -eq $sha.ToUpper()) {
        Write-Host "ok   $name"
        continue
    }
    Write-Host "get  $name"
    Invoke-WebRequest -Uri $url -OutFile "$out.part" -UseBasicParsing
    $got = (Get-FileHash "$out.part" -Algorithm SHA256).Hash
    if ($got -ne $sha.ToUpper()) {
        Remove-Item "$out.part"
        throw "$name`: SHA-256 $got does not match the pinned $sha"
    }
    Move-Item -Force "$out.part" $out
}
Write-Host "test-media/real: $($files.Count) files"
