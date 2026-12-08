#include "hikari/application/subtitle_render.h"

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstring>

#if defined(_M_X64) || defined(__x86_64__)
#include <emmintrin.h>
#define HIKARI_COMPOSITE_SSE2 1
#endif

namespace hikari::application {

namespace {
std::atomic<std::uint64_t> g_fontReloads{0};

#ifdef HIKARI_COMPOSITE_SSE2
// compositeOverlay's rule on four pixels; the picture keeps its alpha byte.
__m128i compositeFour(__m128i over, __m128i under)
{
    const __m128i zero = _mm_setzero_si128();
    const auto two = [&](__m128i o, __m128i d) {
        const __m128i alpha =
            _mm_shufflehi_epi16(_mm_shufflelo_epi16(o, _MM_SHUFFLE(3, 3, 3, 3)), _MM_SHUFFLE(3, 3, 3, 3));
        const __m128i inverse = _mm_sub_epi16(_mm_set1_epi16(255), alpha);
        const __m128i t = _mm_add_epi16(_mm_mullo_epi16(d, inverse), _mm_set1_epi16(127));
        return _mm_srli_epi16(_mm_add_epi16(_mm_add_epi16(t, _mm_set1_epi16(1)), _mm_srli_epi16(t, 8)), 8);
    };
    const __m128i kept = _mm_packus_epi16(two(_mm_unpacklo_epi8(over, zero), _mm_unpacklo_epi8(under, zero)),
                                          two(_mm_unpackhi_epi8(over, zero), _mm_unpackhi_epi8(under, zero)));
    const __m128i alphaBytes = _mm_set1_epi32(static_cast<int>(0xff000000u));
    return _mm_or_si128(_mm_andnot_si128(alphaBytes, _mm_adds_epu8(kept, over)), _mm_and_si128(alphaBytes, under));
}
#endif
}

void reloadSubtitleFonts()
{
    g_fontReloads.fetch_add(1, std::memory_order_relaxed);
}

std::uint64_t subtitleFontsReloads()
{
    return g_fontReloads.load(std::memory_order_relaxed);
}

void compositeOverlay(const OverlayFrame &overlay, std::uint8_t *bgra, int width, int height, std::ptrdiff_t stride)
{
    if (overlay.empty || overlay.width != width || overlay.height != height || overlay.pixels.empty())
        return;
    for (int y = 0; y < height; ++y) {
        std::uint8_t *dst = bgra + y * stride;
        const std::uint8_t *src = overlay.pixels.data() + static_cast<std::ptrdiff_t>(y) * overlay.stride;
        int x = 0;
#ifdef HIKARI_COMPOSITE_SSE2
        for (; x + 16 <= width * 4; x += 16) {
            const __m128i over = _mm_loadu_si128(reinterpret_cast<const __m128i *>(src + x));
            if (_mm_movemask_epi8(_mm_cmpeq_epi8(over, _mm_setzero_si128())) == 0xffff)
                continue;
            auto *under = reinterpret_cast<__m128i *>(dst + x);
            _mm_storeu_si128(under, compositeFour(over, _mm_loadu_si128(under)));
        }
#endif
        for (; x < width * 4; x += 4) {
            std::uint32_t word;
            std::memcpy(&word, src + x, 4);
            if (!word)
                continue;
            const unsigned inv = 255u - src[x + 3];
            for (int c = 0; c < 3; ++c)
                dst[x + c] = static_cast<std::uint8_t>(std::min(255u, src[x + c] + (dst[x + c] * inv + 127u) / 255u));
        }
    }
}

OverlaySize overlaySizeFor(int videoWidth, int videoHeight, std::optional<ScreenView> screen)
{
    OverlaySize size{videoWidth, videoHeight, videoWidth, videoHeight};
    if (!screen || screen->width <= 0 || screen->height <= 0 || videoWidth <= 0 || videoHeight <= 0)
        return size;
    constexpr double kMaxWidth = 7680, kMaxHeight = 4320;
    const double fit = std::min({1.0, kMaxWidth / screen->width, kMaxHeight / screen->height});
    size.width = std::max(1, static_cast<int>(screen->width * fit + 0.5));
    size.height = std::max(1, static_cast<int>(screen->height * fit + 0.5));
    const PixelRect &v = screen->visible;
    if (v.width <= 0 || v.height <= 0)
        return size;
    constexpr int kPanMargin = 128;
    const int x0 = std::max(0, static_cast<int>(std::floor(v.x * fit)) - kPanMargin);
    const int y0 = std::max(0, static_cast<int>(std::floor(v.y * fit)) - kPanMargin);
    const int x1 = std::min(size.width, static_cast<int>(std::ceil((v.x + v.width) * fit)) + kPanMargin);
    const int y1 = std::min(size.height, static_cast<int>(std::ceil((v.y + v.height) * fit)) + kPanMargin);
    if (x1 <= x0 || y1 <= y0 || (x0 == 0 && y0 == 0 && x1 == size.width && y1 == size.height))
        return size;
    size.window = {x0, y0, x1 - x0, y1 - y0};
    return size;
}

}
