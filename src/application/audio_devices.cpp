#include "hikari/application/audio_devices.h"

#include <algorithm>
#include <utility>

namespace hikari::application {

OutputRoute resolveOutputRoute(const std::vector<SystemOutputDevice> &devices, std::string_view chosenId)
{
    if (!chosenId.empty())
        if (const auto it = std::ranges::find(devices, chosenId, &SystemOutputDevice::id); it != devices.end())
            return {it->id, it->name, false};
    if (const auto it = std::ranges::find(devices, true, &SystemOutputDevice::isDefault); it != devices.end())
        return {it->id, it->name, true};
    if (!devices.empty())
        return {devices.front().id, devices.front().name, true};
    return {};
}

FirstListingInBackground::FirstListingInBackground(std::shared_ptr<AudioDevicesPort> inner, Run background, Run owner)
    : m_state(std::make_shared<State>(State{std::move(inner)})), m_background(std::move(background)),
      m_owner(std::move(owner))
{
}

FirstListingInBackground::~FirstListingInBackground()
{
    if (!m_state)
        return;
    m_state->alive = false;
    if (m_state->listed)
        m_state->inner->setChangedCallback({});
}

std::vector<SystemOutputDevice> FirstListingInBackground::outputs() const
{
    if (m_state->listed)
        return m_state->inner->outputs();
    if (!std::exchange(m_state->started, true)) {
        m_background([state = m_state, owner = m_owner] {
            state->inner->outputs();
            owner([state] {
                if (!state->alive)
                    return;
                state->listed = true;
                state->inner->setChangedCallback([weak = std::weak_ptr<State>(state)] {
                    if (const auto s = weak.lock(); s && s->alive && s->changed)
                        s->changed();
                });
                if (state->changed)
                    state->changed();
            });
        });
    }
    return {};
}

void FirstListingInBackground::setChangedCallback(std::function<void()> changed)
{
    m_state->changed = std::move(changed);
}

AudioOutputRouting::AudioOutputRouting(AudioDevicesPort &devices, std::function<std::string()> chosen, Moved moved)
    : m_devices(devices), m_chosen(std::move(chosen)), m_moved(std::move(moved))
{
    m_route = resolveOutputRoute(m_devices.outputs(), m_chosen());
    m_devices.setChangedCallback([this] { refresh(); });
}

AudioOutputRouting::~AudioOutputRouting()
{
    m_devices.setChangedCallback({});
}

void AudioOutputRouting::refresh()
{
    OutputRoute route = resolveOutputRoute(m_devices.outputs(), m_chosen());
    if (route == m_route)
        return;
    m_route = std::move(route);
    if (m_moved)
        m_moved(m_route);
}

std::vector<OutputDeviceChoice> outputDeviceChoices(const std::vector<SystemOutputDevice> &devices,
                                                    std::string_view chosenId, std::string_view chosenName)
{
    using Kind = OutputDeviceChoice::Kind;
    std::vector<OutputDeviceChoice> out{{Kind::SystemDefault, {}, {}}};
    for (const auto &device : devices)
        out.push_back({Kind::Device, device.id, device.name});
    if (!chosenId.empty() && std::ranges::find(devices, chosenId, &SystemOutputDevice::id) == devices.end())
        out.push_back({Kind::Missing, std::string(chosenId), std::string(chosenName.empty() ? chosenId : chosenName)});
    return out;
}

}
