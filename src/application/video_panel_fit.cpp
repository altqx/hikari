#include "hikari/application/video_panel_fit.h"

#include "hikari-video-panel-fit-bridge/src/lib.rs.h"
#include "rust/cxx.h"

namespace hikari::application::visual {

namespace {

::hikari::rust::video_panel_fit::Size toRust(IntSize size)
{
    return {size.width, size.height};
}

IntSize fromRust(::hikari::rust::video_panel_fit::Size size)
{
    return {size.width, size.height};
}

::hikari::rust::video_panel_fit::Bounds toRust(SizeBounds bounds)
{
    return {bounds.minWidth, bounds.minHeight, bounds.maxWidth, bounds.maxHeight};
}

::hikari::rust::video_panel_fit::SnapAxis toRust(PanelSnapAxis axis)
{
    switch (axis) {
    case PanelSnapAxis::Width:
        return ::hikari::rust::video_panel_fit::SnapAxis::Width;
    case PanelSnapAxis::Height:
        return ::hikari::rust::video_panel_fit::SnapAxis::Height;
    case PanelSnapAxis::Both:
        return ::hikari::rust::video_panel_fit::SnapAxis::Both;
    }
    return ::hikari::rust::video_panel_fit::SnapAxis::Both;
}

}

bool stageHasNoBars(IntSize stage, double aspect)
{
    try {
        return ::hikari::rust::video_panel_fit::has_no_bars(toRust(stage), aspect);
    } catch (const ::rust::Error &) {
        return false;
    }
}

IntSize snapPanelPicture(IntSize stage, double aspect, PanelSnapAxis axis, SizeBounds bounds)
{
    try {
        return fromRust(::hikari::rust::video_panel_fit::snap_size(toRust(stage), aspect, toRust(axis), toRust(bounds)));
    } catch (const ::rust::Error &) {
        return stage;
    }
}

IntSize wheelStepPanelPicture(IntSize displayed, double aspect, double notches, PanelSnapAxis axis, SizeBounds bounds)
{
    try {
        return fromRust(::hikari::rust::video_panel_fit::wheel_step_size(toRust(displayed), aspect, notches,
                                                                         toRust(axis), toRust(bounds)));
    } catch (const ::rust::Error &) {
        return displayed;
    }
}

}
