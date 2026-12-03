set -u; mkdir -p out/logs; B=out/build/remote
CC=/usr/bin/gcc CXX=/usr/bin/g++ cmake -B $B -DHIKARI_VERSION_SUFFIX=beta.6 > out/logs/configure5.log 2>&1 || { tail -20 out/logs/configure5.log; exit 1; }
CC=/usr/bin/gcc CXX=/usr/bin/g++ cmake --build $B -j$HK_JOBS --target hikari_ui_release_screenshots_tests hikari_ui_shell_tests hikari_ui_grammar_tests hikari_ui_saved_layouts_tests hikari_ui_template_editor_shell_tests hikari_ui_crash_report_session_tests hikari_ui_automation_dialog_tests hikari_ui_automation_submenus_tests hikari_ui_automation_repeat_tests hikari_ui_karaoke_preset_tests hikari_ui_popup_kit_tests hikari_ui_typesetting_preset_tests hikari_ui_translation_preset_tests > out/logs/build5.log 2>&1 || { grep -m5 -B2 -A8 "error:" out/logs/build5.log; tail -5 out/logs/build5.log; exit 1; }
rm -rf out/shots out/gated
F=/home/altq/Work/hikari-wt/fixtures; S=$PWD/out/shots; mkdir -p $S; : > out/logs/shots.summary
for fn in getStartedTour getStartedTypesetting whatsNewPicture basicsLineEditor basicsVideoFullscreen translationTranslationMode basicsGridHiddenLines checkingSubtitleComparison homeTypesetting homeNodeEffectsOnRayMv homeNodeEffectsMode karaokeKaraokeModeOnRayMv customizeLayoutsStillOnRayMv karaokeRenderCostOnRayMv translationReference customizeKaraokeLayoutOnRayMv karaokeSplitAndJoinOnRayMv karaokeOnsetSnapOnRayMv karaokeFuriganaOnRayMv karaokeTemplaterOnRayMv homeProjects homeWindows homeMotionTracking homeChecking homePlugins homeAiReview pluginsAutomationMenu homeAutomation basicsExplorerMenuWithoutFilm basicsGridMenu basicsLineGroups basicsVideoMenu basicsPhantom basicsStyleCatalogueWithoutFilm basicsTimingHelpersWithoutFilm checkingSpellingMenuWithoutFilm karaokeTemplateLanguageWithoutFilm typesettingPerspectiveOrigin aiAiMenu ; do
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
R=$PWD/out/gated; rm -rf $R; mkdir -p $R; : > out/logs/gated.summary
run(){ bin=$1; fn=$2; d=$R/$bin/$fn; mkdir -p $d; p=$(mktemp -d)
  export HIKARI_SURFACE_SHOT_DIR=$d HIKARI_SETTINGS_SHOT_DIR=$d HIKARI_PU7_SHOT_DIR=$d HIKARI_AUTOMATION_SHOT_DIR=$d HIKARI_TEMPLATE_SHOT_DIR=$d HIKARI_DIALOG_SHOT_DIR=$d HIKARI_E4_SHOT_DIR=$d HIKARI_LANGUAGE_SHOT_DIR=$d HIKARI_RESOLUTION_SHOT_DIR=$d HIKARI_STATUS_SHOT_DIR=$d HIKARI_PLUGIN_SHOT_DIR=$d HIKARI_AREA9_SHOT_DIR=$d HIKARI_TAG_SHOT_DIR=$d
  XDG_CONFIG_HOME=$p/c XDG_DATA_HOME=$p/d XDG_CACHE_HOME=$p/k timeout 1800 xvfb-run -a -s "-screen 0 1920x1200x24" $B/tests/ui/hikari_ui_$bin $fn > out/logs/g-$bin-$fn.log 2>&1
  echo "$bin $fn rc=$? files=$(find $d -type f | wc -l)" >> out/logs/gated.summary; rm -rf $p; }
for fn in gettingStartedNewUserScreenshots automationProgressScreenshots automationPanelScreenshots userFolderScreenshots audioPanelScreenshots videoAndAudioMenuScreenshots pu6Screenshots shiftTimesScreenshots styleManagerScreenshots settingsWindowScreenshots gettingStartedScreenshots contextMenuScreenshots kanjiTimerScreenshots nodeAddScreenshots audioTapScreenshots pluginMarketplaceScreenshots pluginPanelScreenshots pu2Screenshots fontPopupsScreenshots visualPerspectiveScreenshots visualDrawingScreenshots visualShifterAndTagsScreenshots visualToolbarAdaptiveScreenshots; do run shell_tests $fn; done
run grammar_tests screenshots; run saved_layouts_tests surfaceScreenshots
run template_editor_shell_tests screenshots; run template_editor_shell_tests presetScreenshots
for fn in crashWindowSendsOnlyOnSendReport freezeNoticeOpensReportAFreeze reportIssueOpensTheFilledForm; do run crash_report_session_tests $fn; done
run automation_dialog_tests screenshots; run automation_submenus_tests screenshots; run automation_repeat_tests screenshots
run karaoke_preset_tests karaokeScreenshots; run popup_kit_tests kitScreenshots
run typesetting_preset_tests typesettingScreenshots; run translation_preset_tests tagsFromOriginalScreenshots
cat out/logs/shots.summary out/logs/gated.summary | grep -v "rc=0"; df -h / | tail -1
p=$(mktemp -d); XDG_CONFIG_HOME=$p/c XDG_DATA_HOME=$p/d XDG_CACHE_HOME=$p/k timeout 1800 xvfb-run -a -s "-screen 0 1920x1200x24" $B/tests/ui/hikari_ui_crash_report_session_tests > out/logs/crash-full.log 2>&1; echo "crash_report_session_tests full rc=$?"; grep -E "^Totals|FAIL" out/logs/crash-full.log | head; rm -rf $p
