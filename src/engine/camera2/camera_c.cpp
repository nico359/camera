// SPDX-License-Identifier: GPL-2.0-only
// Copyright (C) 2026 Sean Pollard <spollard08@gmail.com>
//
// camera_c.cpp — C API implementation over CameraSession + PreviewRenderer.

#include "camera_c.h"

#include "CameraSession.h"
#include "PreviewRenderer.h"

#include <algorithm>
#include <atomic>
#include <cstdio>
#include <new>
#include <string>

using furicam::CameraSession;
using furicam::PreviewRenderer;

struct fc2_camera {
    // Declared before `session`: members are destroyed in reverse order, and
    // the session's writer thread must be joined before these atomics go away
    // (a queued writer job may still read them while draining).
    std::atomic<fc2_photo_callback> photoCb{nullptr};
    std::atomic<void*>              photoUser{nullptr};
    std::atomic<fc2_shutter_callback> shutterCb{nullptr};
    std::atomic<void*>                shutterUser{nullptr};
    std::atomic<fc2_analysis_callback> analysisCb{nullptr};
    std::atomic<void*>                 analysisUser{nullptr};

    CameraSession   session;
    PreviewRenderer renderer;
    std::string     openId;
    int             sensorOrientation = 0;
    bool            mirror = false;
};

extern "C" {

int camera2_runtime_available(void);

int fc2_available(void)
{
    if (CameraSession::isHostStub())
        return 0;
    return camera2_runtime_available();
}

fc2_camera* fc2_open_id(const char* id)
{
    if (!id || CameraSession::isHostStub())
        return nullptr;

    auto* c = new (std::nothrow) fc2_camera();
    if (!c)
        return nullptr;
    if (!c->session.enumerate()) {
        delete c;
        return nullptr;
    }

    int orient = -1;
    for (const auto& ci : c->session.cameras()) {
        if (ci.id == id) {
            orient = ci.sensorOrientation;
            break;
        }
    }
    if (orient < 0 || !c->session.open(id)) {
        delete c;
        return nullptr;
    }
    c->openId = id;
    c->sensorOrientation = orient;
    return c;
}

fc2_camera* fc2_open(int facing)
{
    if (CameraSession::isHostStub())
        return nullptr;
    auto* c = new (std::nothrow) fc2_camera();
    if (!c)
        return nullptr;
    if (!c->session.enumerate() || c->session.cameras().empty()) {
        delete c;
        return nullptr;
    }
    const auto& cams = c->session.cameras();
    std::string id = cams.front().id;
    int orient = cams.front().sensorOrientation;
    for (const auto& ci : cams) {
        if (ci.facing == facing) {
            id = ci.id;
            orient = ci.sensorOrientation;
            break;
        }
    }
    if (!c->session.open(id)) {
        delete c;
        return nullptr;
    }
    c->openId = id;
    c->sensorOrientation = orient;
    return c;
}

int fc2_list_open_cameras(fc2_camera* c, fc2_camera_info* out, int max)
{
    if (!c || !out || max <= 0)
        return 0;

    int n = 0;
    for (const auto& ci : c->session.cameras()) {
        if (n >= max)
            break;
        std::snprintf(out[n].id, sizeof(out[n].id), "%s", ci.id.c_str());
        out[n].facing = ci.facing;
        out[n].sensor_orientation = ci.sensorOrientation;
        ++n;
    }
    return n;
}

void fc2_close(fc2_camera* c)
{
    if (!c)
        return;
    // Detach the Rust-side sink before the writer thread is joined.  The
    // callback may already have been copied out of the session's mutex, so it
    // also checks for a null callback before dereferencing `c`.
    fc2_set_photo_callback(c, nullptr, nullptr);
    fc2_set_shutter_callback(c, nullptr, nullptr);
    fc2_set_analysis_callback(c, nullptr, nullptr);
    c->session.close();
    delete c;
}

int fc2_sensor_orientation(fc2_camera* c) { return c ? c->sensorOrientation : 0; }

int fc2_start_preview(fc2_camera* c, int width, int height)
{
    return fc2_start_preview_with_still(c, width, height, 1);
}

int fc2_start_preview_with_still(fc2_camera* c, int width, int height, int with_still)
{
    if (!c)
        return 0;
    return c->session.startPreview(width, height, AIMAGE_FORMAT_PRIVATE,
                                   AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE, 30,
                                   with_still != 0)
               ? 1 : 0;
}

void fc2_stop_preview(fc2_camera* c) { if (c) c->session.stopPreview(); }

int fc2_render_preview(fc2_camera* c, int view_w, int view_h, int rotation_deg)
{
    return fc2_render_preview_cropped(c, view_w, view_h, rotation_deg, 1.0f, 1.0f);
}

int fc2_render_preview_cropped(fc2_camera* c, int view_w, int view_h, int rotation_deg,
                               float crop_x, float crop_y)
{
    if (!c)
        return 0;
    return c->renderer.render(c->session.previewReader(), view_w, view_h, rotation_deg,
                              crop_x, crop_y, c->mirror) ? 1 : 0;
}

void fc2_set_device_rotation(fc2_camera* c, int degrees)
{
    if (c)
        c->session.setDeviceRotation(degrees);
}

void fc2_set_preview_mirror(fc2_camera* c, int on)
{
    if (c)
        c->mirror = (on != 0);
}

void fc2_set_frame_callback(fc2_camera* c, void (*cb)(void*), void* user)
{
    if (!c)
        return;
    if (cb)
        c->session.setFrameCallback([cb, user] { cb(user); });
    else
        c->session.setFrameCallback({});
}

void fc2_set_shutter_callback(fc2_camera* c, fc2_shutter_callback cb, void* user)
{
    if (!c)
        return;
    if (cb) {
        c->shutterUser.store(user);
        c->shutterCb.store(cb);
        c->session.setShutterCallback([c](int64_t timestampNs) {
            auto callback = c->shutterCb.load();
            if (!callback)
                return;
            callback(c->shutterUser.load(), timestampNs);
        });
    } else {
        c->shutterCb.store(nullptr);
        c->shutterUser.store(nullptr);
        c->session.setShutterCallback({});
    }
}

void fc2_set_analysis_callback(fc2_camera* c, fc2_analysis_callback cb, void* user)
{
    if (!c)
        return;
    if (cb) {
        c->analysisUser.store(user);
        c->analysisCb.store(cb);
        c->session.setAnalysisCallback([c](const uint8_t* y, int w, int h, int stride) {
            auto callback = c->analysisCb.load();
            if (!callback)
                return;
            callback(c->analysisUser.load(), y, w, h, stride ? stride : w);
        });
    } else {
        c->analysisCb.store(nullptr);
        c->analysisUser.store(nullptr);
        c->session.setAnalysisCallback({});
    }
}

void fc2_set_white_balance(fc2_camera* c, int app_mode)
{
    if (!c)
        return;
    int m;
    switch (app_mode) {
        case 1:  m = ACAMERA_CONTROL_AWB_MODE_DAYLIGHT;        break;
        case 2:  m = ACAMERA_CONTROL_AWB_MODE_CLOUDY_DAYLIGHT; break;
        case 3:  m = ACAMERA_CONTROL_AWB_MODE_FLUORESCENT;     break;
        case 4:  m = ACAMERA_CONTROL_AWB_MODE_INCANDESCENT;    break;
        default: m = ACAMERA_CONTROL_AWB_MODE_AUTO;            break;
    }
    c->session.setAwbMode(m);
}

void  fc2_set_zoom(fc2_camera* c, float ratio) { if (c) c->session.setZoomRatio(ratio); }
float fc2_max_zoom(fc2_camera* c)              { return c ? c->session.maxZoomRatio() : 4.0f; }
void  fc2_set_torch(fc2_camera* c, int on)     { if (c) c->session.setTorch(on != 0); }
void  fc2_set_flash_mode(fc2_camera* c, int mode) { if (c) c->session.setFlashMode(mode); }
void  fc2_set_ae_lock(fc2_camera* c, int lock) { if (c) c->session.setAeLock(lock != 0); }
void  fc2_set_awb_lock(fc2_camera* c, int lock){ if (c) c->session.setAwbLock(lock != 0); }
void  fc2_set_auto_exposure(fc2_camera* c)     { if (c) c->session.setAutoExposure(); }

void fc2_set_manual_exposure(fc2_camera* c, int iso, int64_t exposure_ns)
{
    if (c)
        c->session.setManualExposure(iso, exposure_ns);
}

void fc2_set_exposure_compensation(fc2_camera* c, int steps)
{
    if (c)
        c->session.setExposureCompensation(steps);
}

void fc2_set_focus_distance(fc2_camera* c, float diopters)
{
    if (c)
        c->session.setFocusDistance(diopters);
}

void fc2_manual_limits_get(fc2_camera* c, fc2_manual_limits* out)
{
    if (!out)
        return;
    *out = fc2_manual_limits{};
    if (!c)
        return;

    const CameraSession::CameraInfo* info = c->session.activeInfo();
    if (!info)
        return;

    out->supported          = info->manualSensor ? 1 : 0;
    out->iso_min            = info->isoMin;
    out->iso_max            = info->isoMax;
    out->exposure_min_ns    = info->exposureMinNs;
    out->exposure_max_ns    = info->exposureMaxNs;
    out->ev_min             = info->evCompMin;
    out->ev_max             = info->evCompMax;
    out->ev_step            = info->evCompStep;
    out->min_focus_distance = info->minFocusDistance;
}

void fc2_set_focus_point(fc2_camera* c, float x, float y) { if (c) c->session.setFocusPoint(x, y); }
int  fc2_focus_assist_lit(fc2_camera* c)
{
    return (c && c->session.focusAssistLit()) ? 1 : 0;
}
int  fc2_af_state(fc2_camera* c) { return c ? c->session.afState() : 0; }
void fc2_clear_focus_assist(fc2_camera* c)
{
    if (c)
        c->session.clearFocusAssist();
}

int fc2_jpeg_sizes(fc2_camera* c, fc2_size* out, int max)
{
    if (!c || !out || max <= 0)
        return 0;

    auto sizes = c->session.jpegSizes();
    std::sort(sizes.begin(), sizes.end(), [](const auto& a, const auto& b) {
        const long areaA = (long)a.width * a.height;
        const long areaB = (long)b.width * b.height;
        if (areaA != areaB)
            return areaA > areaB;
        return a.width > b.width;
    });
    sizes.erase(std::unique(sizes.begin(), sizes.end(), [](const auto& a, const auto& b) {
        return a.width == b.width && a.height == b.height;
    }), sizes.end());

    int n = 0;
    for (const auto& s : sizes) {
        if (s.width <= 0 || s.height <= 0)
            continue;
        if (n >= max)
            break;
        out[n].width = s.width;
        out[n].height = s.height;
        ++n;
    }
    return n;
}

void fc2_set_jpeg_size(fc2_camera* c, int width, int height)
{
    if (c)
        c->session.setJpegSize(width, height);
}

void fc2_set_jpeg_quality(fc2_camera* c, int quality)
{
    if (c)
        c->session.setJpegQuality(quality);
}

int fc2_capture_photo(fc2_camera* c, const char* path)
{
    return (c && path && c->session.capturePhoto(path)) ? 1 : 0;
}

int fc2_capture_burst(fc2_camera* c, const char* const* paths, int count,
                      const int* ev_brackets)
{
    if (!c || !paths || count <= 0)
        return 0;

    std::vector<std::string> destinations;
    destinations.reserve((size_t)count);
    for (int i = 0; i < count; ++i) {
        if (!paths[i])
            return 0;
        destinations.emplace_back(paths[i]);
    }

    std::vector<int> evs;
    if (ev_brackets)
        evs.assign(ev_brackets, ev_brackets + count);

    return c->session.captureBurst(destinations, 0, evs) ? 1 : 0;
}

void fc2_set_photo_callback(fc2_camera* c, fc2_photo_callback cb, void* user)
{
    if (!c)
        return;
    if (cb) {
        c->photoUser.store(user);
        c->photoCb.store(cb);
        c->session.setPhotoCallback([c](const std::string& path, bool ok) {
            auto callback = c->photoCb.load();
            if (!callback)
                return;
            callback(c->photoUser.load(), path.c_str(), ok ? 1 : 0);
        });
    } else {
        c->photoCb.store(nullptr);
        c->photoUser.store(nullptr);
        c->session.setPhotoCallback({});
    }
}

int fc2_start_recording(fc2_camera* c, const char* path, int width, int height, int fps, int bitrate)
{
    return (c && path && c->session.startRecording(path, width, height, fps, bitrate)) ? 1 : 0;
}

void fc2_stop_recording(fc2_camera* c) { if (c) c->session.stopRecording(); }

int fc2_enter_video_mode(fc2_camera* c, int width, int height, int fps, int bitrate)
{
    return (c && c->session.enterVideoMode(width, height, fps, bitrate)) ? 1 : 0;
}

void fc2_exit_video_mode(fc2_camera* c) { if (c) c->session.exitVideoMode(); }
int  fc2_prepare_recording(fc2_camera* c)
{
    return (c && c->session.prepareRecording()) ? 1 : 0;
}
void fc2_release_recording(fc2_camera* c) { if (c) c->session.releaseRecording(); }
int  fc2_is_recording(fc2_camera* c) { return (c && c->session.isRecording()) ? 1 : 0; }
int  fc2_recording_write_failed(fc2_camera* c)
{
    return (c && c->session.recordingWriteFailed()) ? 1 : 0;
}
void fc2_set_video_stabilization(fc2_camera* c, int on)
{
    if (c)
        c->session.setVideoStabilization(on != 0);
}

} // extern "C"
