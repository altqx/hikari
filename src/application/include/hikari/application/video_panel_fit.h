#pragma once

namespace hikari::application::visual {

struct IntSize {
    int width = 0, height = 0;
    bool operator==(const IntSize &) const = default;
};

struct SizeBounds {
    int minWidth = 1, minHeight = 1;
    int maxWidth = 1, maxHeight = 1;
    bool operator==(const SizeBounds &) const = default;
};

enum class PanelSnapAxis { Both, Width, Height };

/// True when `stage` shows a picture of `aspect` (height / width) with no letterbox or pillarbox bars.
bool stageHasNoBars(IntSize stage, double aspect);

/// Snaps `stage` to `aspect` (height / width) along `axis`, clamped to `bounds`.
IntSize snapPanelPicture(IntSize stage, double aspect, PanelSnapAxis axis, SizeBounds bounds);

/// Computes the snapped picture size after `notches` wheel steps (±12.5 % of `displayed` per notch).
IntSize wheelStepPanelPicture(IntSize displayed, double aspect, double notches, PanelSnapAxis axis,
                              SizeBounds bounds);

}
