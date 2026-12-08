# Plain C++ subtitle core: no Qt, window, device or service-lookup dependency.
add_library(hikari_core STATIC module.cpp checked.cpp time.cpp frame_timeline.cpp document.cpp ass_load.cpp ass_save.cpp style.cpp srt.cpp line_formats.cpp subtitle_load.cpp text_projection.cpp tag_transfer.cpp tag_commands.cpp editor_font_colour.cpp colour_space.cpp frame_shrink.cpp clipboard_rows.cpp export.cpp export_flat.cpp export_ttml.cpp export_srv3.cpp line_groups.cpp legacy_regex.cpp spelling.cpp spelling_scripts.cpp matroska.cpp tag_list.cpp snippet.cpp lua_pattern.cpp tag_cleanup.cpp editor_syntax.cpp ass_attachments.cpp extradata.cpp lyrics_import.cpp text_import.cpp lyrics_krc.cpp lyrics_ttml.cpp karaoke_checks.cpp graphemes.cpp aegisub_folds.cpp
    grammar.cpp srv3_net.cpp srv3_model.cpp srv3_ass.cpp srv3_karaoke.cpp srv3_ytt.cpp srv3_options.cpp srv3_xml.cpp srv3_import.cpp)
target_include_directories(hikari_core PUBLIC include)
# srv3 output must match YTSubConverter's float arithmetic, which never fuses multiply-adds.
if(NOT MSVC)
    set_source_files_properties(srv3_model.cpp srv3_ass.cpp srv3_karaoke.cpp srv3_ytt.cpp srv3_import.cpp PROPERTIES COMPILE_OPTIONS -ffp-contract=off)
endif()
target_compile_features(hikari_core PUBLIC cxx_std_23)
# 16-bit PCRE2, matching HikariSub legacy's regex engine on UTF-16 text.
target_link_libraries(hikari_core PRIVATE PCRE2::16BIT)
target_link_libraries(hikari_core PUBLIC absl::flat_hash_map absl::flat_hash_set Boost::dynamic_bitset)
target_link_libraries(hikari_core PUBLIC hikari_app_rs PRIVATE hikari_rust_headers)
hikari_module(hikari_core ALLOW PCRE2::16BIT Boost::dynamic_bitset hikari_app_rs hikari_rust_headers)
