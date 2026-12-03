set -u; mkdir -p out/logs; B=out/build/remote
CC=/usr/bin/gcc CXX=/usr/bin/g++ cmake --build $B -j$HK_JOBS --target hikari_ui_release_screenshots_tests > out/logs/build2.log 2>&1 || { tail -30 out/logs/build2.log; exit 1; }
F=/home/altq/Work/hikari-wt/fixtures; S=$PWD/out/shots; mkdir -p $S; : > out/logs/shots.summary
for fn in getStartedTour getStartedTypesetting whatsNewPicture basicsLineEditor basicsVideoFullscreen translationTranslationMode basicsGridHiddenLines checkingSubtitleComparison homeTypesetting homeNodeEffectsOnRayMv homeNodeEffectsMode karaokeKaraokeModeOnRayMv customizeKaraokeLayoutOnRayMv karaokeSplitAndJoinOnRayMv karaokeOnsetSnapOnRayMv karaokeFuriganaOnRayMv karaokeTemplaterOnRayMv homeProjects homeWindows homeMotionTracking homeChecking homePlugins homeAiReview pluginsAutomationMenu homeAutomation basicsExplorerMenuWithoutFilm basicsGridMenu basicsLineGroups basicsVideoMenu basicsPhantom basicsStyleCatalogueWithoutFilm basicsTimingHelpersWithoutFilm checkingSpellingMenuWithoutFilm karaokeTemplateLanguageWithoutFilm typesettingPerspectiveOrigin aiAiMenu; do
  p=$(mktemp -d); extra=""
  case $fn in homePlugins) extra="QT_SCALE_FACTOR=1.3216";; esac
  env $extra XDG_CONFIG_HOME=$p/c XDG_DATA_HOME=$p/d XDG_CACHE_HOME=$p/k \
    HIKARI_SURFACE_SHOT_DIR=$S \
    HIKARI_SHOT_VIDEO=$F/sprite-fright/sprite-fright.webm HIKARI_SHOT_SUBTITLES=$F/sprite-fright/subtitles/sprite-fright.en.srt \
    "HIKARI_SHOT_KARAOKE_VIDEO=$F/ray-mv/[Jibrill] Chou Kaguya-hime! - ray MV v2.mkv" \
    "HIKARI_SHOT_KARAOKE_SUBTITLES=$F/ray-mv/[Jibrill] Chou Kaguya-hime! - ray MV v2.ass" \
    HIKARI_SHOT_KARAOKE_FONTS=$F/ray-mv/fonts HIKARI_SHOT_MARKETPLACE=$F/marketplace-serial9 \
    timeout 900 xvfb-run -a -s "-screen 0 1920x1200x24" $B/tests/ui/hikari_ui_release_screenshots_tests $fn > out/logs/shot-$fn.log 2>&1
  echo "$fn rc=$?" >> out/logs/shots.summary; rm -rf $p
done
cat out/logs/shots.summary; find $S -type f | wc -l; df -h / | tail -1
