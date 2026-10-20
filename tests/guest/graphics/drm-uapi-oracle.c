#define _GNU_SOURCE
/*
 * Linux DRM UAPI oracle.  Build without libdrm:
 *   cc -std=c11 -Wall -Wextra -Werror -o drm-uapi-oracle drm-uapi-oracle.c
 *
 * Output is deliberately line-oriented and machine readable.  A missing DRM
 * device, or an operation unavailable on this particular virtual GPU, is a
 * SKIP rather than a failure: this probe records the Linux ABI surface.
 */
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <linux/dma-buf.h>
#include <linux/sync_file.h>
#include <poll.h>
#include <signal.h>
#include <sys/time.h>
#include <time.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/types.h>
#include <unistd.h>

#include <drm/drm.h>
#include <drm/drm_mode.h>
#include <drm/virtgpu_drm.h>

#if !defined(__x86_64__)
#error "graphics oracle requires the x86_64 Linux ABI"
#endif

#define DRM_EVENT_FLIP_COMPLETE 0x02
#define ABI_STRUCT(type) printf("TK_DRM_ABI struct=%s size=%zu align=%zu\n", #type, sizeof(type), _Alignof(type))
#define ABI_FIELD(type, field) printf("TK_DRM_ABI field=%s.%s offset=%zu\n", #type, #field, offsetof(type, field))
#define ABI_IOCTL(name) printf("TK_DRM_ABI ioctl=%s value=0x%lx\n", #name, (unsigned long)(name))

static void abi_oracle(void) {
    ABI_STRUCT(struct drm_version); ABI_FIELD(struct drm_version, version_major); ABI_FIELD(struct drm_version, version_minor); ABI_FIELD(struct drm_version, version_patchlevel); ABI_FIELD(struct drm_version, name_len); ABI_FIELD(struct drm_version, name); ABI_FIELD(struct drm_version, date_len); ABI_FIELD(struct drm_version, date); ABI_FIELD(struct drm_version, desc_len); ABI_FIELD(struct drm_version, desc);
    ABI_STRUCT(struct drm_auth); ABI_FIELD(struct drm_auth, magic);
    ABI_STRUCT(struct drm_get_cap); ABI_FIELD(struct drm_get_cap, capability); ABI_FIELD(struct drm_get_cap, value);
    ABI_STRUCT(struct drm_set_client_cap); ABI_FIELD(struct drm_set_client_cap, capability); ABI_FIELD(struct drm_set_client_cap, value);
    ABI_STRUCT(struct drm_gem_close); ABI_FIELD(struct drm_gem_close, handle); ABI_FIELD(struct drm_gem_close, pad);
    ABI_STRUCT(struct drm_prime_handle); ABI_FIELD(struct drm_prime_handle, handle); ABI_FIELD(struct drm_prime_handle, flags); ABI_FIELD(struct drm_prime_handle, fd);
    ABI_STRUCT(struct drm_set_version); ABI_FIELD(struct drm_set_version, drm_di_major); ABI_FIELD(struct drm_set_version, drm_di_minor); ABI_FIELD(struct drm_set_version, drm_dd_major); ABI_FIELD(struct drm_set_version, drm_dd_minor);
    ABI_STRUCT(struct drm_mode_modeinfo); ABI_FIELD(struct drm_mode_modeinfo, clock); ABI_FIELD(struct drm_mode_modeinfo, hdisplay); ABI_FIELD(struct drm_mode_modeinfo, hsync_start); ABI_FIELD(struct drm_mode_modeinfo, hsync_end); ABI_FIELD(struct drm_mode_modeinfo, htotal); ABI_FIELD(struct drm_mode_modeinfo, hskew); ABI_FIELD(struct drm_mode_modeinfo, vdisplay); ABI_FIELD(struct drm_mode_modeinfo, vsync_start); ABI_FIELD(struct drm_mode_modeinfo, vsync_end); ABI_FIELD(struct drm_mode_modeinfo, vtotal); ABI_FIELD(struct drm_mode_modeinfo, vscan); ABI_FIELD(struct drm_mode_modeinfo, vrefresh); ABI_FIELD(struct drm_mode_modeinfo, flags); ABI_FIELD(struct drm_mode_modeinfo, type); ABI_FIELD(struct drm_mode_modeinfo, name);
    ABI_STRUCT(struct drm_mode_card_res); ABI_FIELD(struct drm_mode_card_res, fb_id_ptr); ABI_FIELD(struct drm_mode_card_res, crtc_id_ptr); ABI_FIELD(struct drm_mode_card_res, connector_id_ptr); ABI_FIELD(struct drm_mode_card_res, encoder_id_ptr); ABI_FIELD(struct drm_mode_card_res, count_fbs); ABI_FIELD(struct drm_mode_card_res, count_crtcs); ABI_FIELD(struct drm_mode_card_res, count_connectors); ABI_FIELD(struct drm_mode_card_res, count_encoders); ABI_FIELD(struct drm_mode_card_res, min_width); ABI_FIELD(struct drm_mode_card_res, max_width); ABI_FIELD(struct drm_mode_card_res, min_height); ABI_FIELD(struct drm_mode_card_res, max_height);
    ABI_STRUCT(struct drm_mode_crtc); ABI_FIELD(struct drm_mode_crtc, set_connectors_ptr); ABI_FIELD(struct drm_mode_crtc, count_connectors); ABI_FIELD(struct drm_mode_crtc, crtc_id); ABI_FIELD(struct drm_mode_crtc, fb_id); ABI_FIELD(struct drm_mode_crtc, x); ABI_FIELD(struct drm_mode_crtc, y); ABI_FIELD(struct drm_mode_crtc, gamma_size); ABI_FIELD(struct drm_mode_crtc, mode_valid); ABI_FIELD(struct drm_mode_crtc, mode);
    ABI_STRUCT(struct drm_mode_crtc_lut); ABI_FIELD(struct drm_mode_crtc_lut, crtc_id); ABI_FIELD(struct drm_mode_crtc_lut, red); ABI_FIELD(struct drm_mode_crtc_lut, green); ABI_FIELD(struct drm_mode_crtc_lut, blue);
    ABI_STRUCT(struct drm_mode_get_encoder); ABI_FIELD(struct drm_mode_get_encoder, encoder_id); ABI_FIELD(struct drm_mode_get_encoder, encoder_type); ABI_FIELD(struct drm_mode_get_encoder, crtc_id); ABI_FIELD(struct drm_mode_get_encoder, possible_crtcs); ABI_FIELD(struct drm_mode_get_encoder, possible_clones);
    ABI_STRUCT(struct drm_mode_get_connector); ABI_FIELD(struct drm_mode_get_connector, encoders_ptr); ABI_FIELD(struct drm_mode_get_connector, modes_ptr); ABI_FIELD(struct drm_mode_get_connector, props_ptr); ABI_FIELD(struct drm_mode_get_connector, prop_values_ptr); ABI_FIELD(struct drm_mode_get_connector, count_modes); ABI_FIELD(struct drm_mode_get_connector, count_props); ABI_FIELD(struct drm_mode_get_connector, count_encoders); ABI_FIELD(struct drm_mode_get_connector, encoder_id); ABI_FIELD(struct drm_mode_get_connector, connector_id); ABI_FIELD(struct drm_mode_get_connector, connector_type); ABI_FIELD(struct drm_mode_get_connector, connector_type_id); ABI_FIELD(struct drm_mode_get_connector, connection); ABI_FIELD(struct drm_mode_get_connector, mm_width); ABI_FIELD(struct drm_mode_get_connector, mm_height); ABI_FIELD(struct drm_mode_get_connector, subpixel); ABI_FIELD(struct drm_mode_get_connector, pad);
    ABI_STRUCT(struct drm_mode_set_plane); ABI_FIELD(struct drm_mode_set_plane, plane_id); ABI_FIELD(struct drm_mode_set_plane, crtc_id); ABI_FIELD(struct drm_mode_set_plane, fb_id); ABI_FIELD(struct drm_mode_set_plane, flags); ABI_FIELD(struct drm_mode_set_plane, crtc_x); ABI_FIELD(struct drm_mode_set_plane, crtc_y); ABI_FIELD(struct drm_mode_set_plane, crtc_w); ABI_FIELD(struct drm_mode_set_plane, crtc_h); ABI_FIELD(struct drm_mode_set_plane, src_x); ABI_FIELD(struct drm_mode_set_plane, src_y); ABI_FIELD(struct drm_mode_set_plane, src_h); ABI_FIELD(struct drm_mode_set_plane, src_w);
    ABI_STRUCT(struct drm_mode_get_plane); ABI_FIELD(struct drm_mode_get_plane, plane_id); ABI_FIELD(struct drm_mode_get_plane, crtc_id); ABI_FIELD(struct drm_mode_get_plane, fb_id); ABI_FIELD(struct drm_mode_get_plane, possible_crtcs); ABI_FIELD(struct drm_mode_get_plane, gamma_size); ABI_FIELD(struct drm_mode_get_plane, count_format_types); ABI_FIELD(struct drm_mode_get_plane, format_type_ptr);
    ABI_STRUCT(struct drm_mode_get_plane_res); ABI_FIELD(struct drm_mode_get_plane_res, plane_id_ptr); ABI_FIELD(struct drm_mode_get_plane_res, count_planes);
    ABI_STRUCT(struct drm_mode_property_enum); ABI_FIELD(struct drm_mode_property_enum, value); ABI_FIELD(struct drm_mode_property_enum, name);
    ABI_STRUCT(struct drm_mode_get_property); ABI_FIELD(struct drm_mode_get_property, values_ptr); ABI_FIELD(struct drm_mode_get_property, enum_blob_ptr); ABI_FIELD(struct drm_mode_get_property, prop_id); ABI_FIELD(struct drm_mode_get_property, flags); ABI_FIELD(struct drm_mode_get_property, name); ABI_FIELD(struct drm_mode_get_property, count_values); ABI_FIELD(struct drm_mode_get_property, count_enum_blobs);
    ABI_STRUCT(struct drm_mode_connector_set_property); ABI_FIELD(struct drm_mode_connector_set_property, value); ABI_FIELD(struct drm_mode_connector_set_property, prop_id); ABI_FIELD(struct drm_mode_connector_set_property, connector_id);
    ABI_STRUCT(struct drm_mode_obj_get_properties); ABI_FIELD(struct drm_mode_obj_get_properties, props_ptr); ABI_FIELD(struct drm_mode_obj_get_properties, prop_values_ptr); ABI_FIELD(struct drm_mode_obj_get_properties, count_props); ABI_FIELD(struct drm_mode_obj_get_properties, obj_id); ABI_FIELD(struct drm_mode_obj_get_properties, obj_type);
    ABI_STRUCT(struct drm_mode_obj_set_property); ABI_FIELD(struct drm_mode_obj_set_property, value); ABI_FIELD(struct drm_mode_obj_set_property, prop_id); ABI_FIELD(struct drm_mode_obj_set_property, obj_id); ABI_FIELD(struct drm_mode_obj_set_property, obj_type);
    ABI_STRUCT(struct drm_mode_get_blob); ABI_FIELD(struct drm_mode_get_blob, blob_id); ABI_FIELD(struct drm_mode_get_blob, data);
    ABI_STRUCT(struct drm_mode_create_blob); ABI_FIELD(struct drm_mode_create_blob, data); ABI_FIELD(struct drm_mode_create_blob, length); ABI_FIELD(struct drm_mode_create_blob, blob_id);
    ABI_STRUCT(struct drm_mode_destroy_blob); ABI_FIELD(struct drm_mode_destroy_blob, blob_id);
    ABI_STRUCT(struct drm_mode_fb_cmd); ABI_FIELD(struct drm_mode_fb_cmd, fb_id); ABI_FIELD(struct drm_mode_fb_cmd, width); ABI_FIELD(struct drm_mode_fb_cmd, height); ABI_FIELD(struct drm_mode_fb_cmd, pitch); ABI_FIELD(struct drm_mode_fb_cmd, bpp); ABI_FIELD(struct drm_mode_fb_cmd, depth); ABI_FIELD(struct drm_mode_fb_cmd, handle);
    ABI_STRUCT(struct drm_mode_fb_cmd2); ABI_FIELD(struct drm_mode_fb_cmd2, fb_id); ABI_FIELD(struct drm_mode_fb_cmd2, handles); ABI_FIELD(struct drm_mode_fb_cmd2, pitches); ABI_FIELD(struct drm_mode_fb_cmd2, offsets); ABI_FIELD(struct drm_mode_fb_cmd2, modifier);
    ABI_STRUCT(struct drm_mode_fb_dirty_cmd); ABI_FIELD(struct drm_mode_fb_dirty_cmd, fb_id); ABI_FIELD(struct drm_mode_fb_dirty_cmd, flags); ABI_FIELD(struct drm_mode_fb_dirty_cmd, color); ABI_FIELD(struct drm_mode_fb_dirty_cmd, num_clips); ABI_FIELD(struct drm_mode_fb_dirty_cmd, clips_ptr);
    ABI_STRUCT(struct drm_mode_cursor); ABI_FIELD(struct drm_mode_cursor, flags); ABI_FIELD(struct drm_mode_cursor, crtc_id); ABI_FIELD(struct drm_mode_cursor, x); ABI_FIELD(struct drm_mode_cursor, y); ABI_FIELD(struct drm_mode_cursor, width); ABI_FIELD(struct drm_mode_cursor, height); ABI_FIELD(struct drm_mode_cursor, handle);
    ABI_STRUCT(struct drm_mode_cursor2); ABI_FIELD(struct drm_mode_cursor2, flags); ABI_FIELD(struct drm_mode_cursor2, crtc_id); ABI_FIELD(struct drm_mode_cursor2, x); ABI_FIELD(struct drm_mode_cursor2, y); ABI_FIELD(struct drm_mode_cursor2, width); ABI_FIELD(struct drm_mode_cursor2, height); ABI_FIELD(struct drm_mode_cursor2, handle); ABI_FIELD(struct drm_mode_cursor2, hot_x); ABI_FIELD(struct drm_mode_cursor2, hot_y);
    ABI_STRUCT(struct drm_mode_crtc_page_flip); ABI_FIELD(struct drm_mode_crtc_page_flip, crtc_id); ABI_FIELD(struct drm_mode_crtc_page_flip, fb_id); ABI_FIELD(struct drm_mode_crtc_page_flip, flags); ABI_FIELD(struct drm_mode_crtc_page_flip, reserved); ABI_FIELD(struct drm_mode_crtc_page_flip, user_data);
    ABI_STRUCT(struct drm_mode_create_dumb); ABI_FIELD(struct drm_mode_create_dumb, height); ABI_FIELD(struct drm_mode_create_dumb, width); ABI_FIELD(struct drm_mode_create_dumb, bpp); ABI_FIELD(struct drm_mode_create_dumb, flags); ABI_FIELD(struct drm_mode_create_dumb, handle); ABI_FIELD(struct drm_mode_create_dumb, pitch); ABI_FIELD(struct drm_mode_create_dumb, size);
    ABI_STRUCT(struct drm_mode_map_dumb); ABI_FIELD(struct drm_mode_map_dumb, handle); ABI_FIELD(struct drm_mode_map_dumb, offset);
    ABI_STRUCT(struct drm_mode_destroy_dumb); ABI_FIELD(struct drm_mode_destroy_dumb, handle);
    ABI_STRUCT(struct drm_mode_atomic); ABI_FIELD(struct drm_mode_atomic, flags); ABI_FIELD(struct drm_mode_atomic, count_objs); ABI_FIELD(struct drm_mode_atomic, objs_ptr); ABI_FIELD(struct drm_mode_atomic, count_props_ptr); ABI_FIELD(struct drm_mode_atomic, props_ptr); ABI_FIELD(struct drm_mode_atomic, prop_values_ptr); ABI_FIELD(struct drm_mode_atomic, reserved); ABI_FIELD(struct drm_mode_atomic, user_data);
    ABI_STRUCT(struct drm_wait_vblank_request); ABI_FIELD(struct drm_wait_vblank_request, type); ABI_FIELD(struct drm_wait_vblank_request, sequence); ABI_FIELD(struct drm_wait_vblank_request, signal);
    ABI_STRUCT(struct drm_wait_vblank_reply); ABI_FIELD(struct drm_wait_vblank_reply, type); ABI_FIELD(struct drm_wait_vblank_reply, sequence); ABI_FIELD(struct drm_wait_vblank_reply, tval_sec); ABI_FIELD(struct drm_wait_vblank_reply, tval_usec); ABI_STRUCT(union drm_wait_vblank);
    ABI_STRUCT(struct drm_syncobj_create); ABI_FIELD(struct drm_syncobj_create, handle); ABI_FIELD(struct drm_syncobj_create, flags);
    ABI_STRUCT(struct drm_syncobj_destroy); ABI_FIELD(struct drm_syncobj_destroy, handle); ABI_FIELD(struct drm_syncobj_destroy, pad);
    ABI_STRUCT(struct drm_syncobj_handle); ABI_FIELD(struct drm_syncobj_handle, handle); ABI_FIELD(struct drm_syncobj_handle, flags); ABI_FIELD(struct drm_syncobj_handle, fd); ABI_FIELD(struct drm_syncobj_handle, pad);
    ABI_STRUCT(struct drm_syncobj_transfer); ABI_FIELD(struct drm_syncobj_transfer, src_handle); ABI_FIELD(struct drm_syncobj_transfer, dst_handle); ABI_FIELD(struct drm_syncobj_transfer, src_point); ABI_FIELD(struct drm_syncobj_transfer, dst_point); ABI_FIELD(struct drm_syncobj_transfer, flags); ABI_FIELD(struct drm_syncobj_transfer, pad);
    ABI_STRUCT(struct drm_syncobj_wait); ABI_FIELD(struct drm_syncobj_wait, handles); ABI_FIELD(struct drm_syncobj_wait, timeout_nsec); ABI_FIELD(struct drm_syncobj_wait, count_handles); ABI_FIELD(struct drm_syncobj_wait, flags); ABI_FIELD(struct drm_syncobj_wait, first_signaled); ABI_FIELD(struct drm_syncobj_wait, pad); ABI_FIELD(struct drm_syncobj_wait, deadline_nsec);
    ABI_STRUCT(struct drm_syncobj_timeline_wait); ABI_FIELD(struct drm_syncobj_timeline_wait, handles); ABI_FIELD(struct drm_syncobj_timeline_wait, points); ABI_FIELD(struct drm_syncobj_timeline_wait, timeout_nsec); ABI_FIELD(struct drm_syncobj_timeline_wait, count_handles); ABI_FIELD(struct drm_syncobj_timeline_wait, flags); ABI_FIELD(struct drm_syncobj_timeline_wait, first_signaled); ABI_FIELD(struct drm_syncobj_timeline_wait, pad); ABI_FIELD(struct drm_syncobj_timeline_wait, deadline_nsec);
    ABI_STRUCT(struct drm_syncobj_eventfd); ABI_FIELD(struct drm_syncobj_eventfd, handle); ABI_FIELD(struct drm_syncobj_eventfd, flags); ABI_FIELD(struct drm_syncobj_eventfd, point); ABI_FIELD(struct drm_syncobj_eventfd, fd); ABI_FIELD(struct drm_syncobj_eventfd, pad);
    ABI_STRUCT(struct drm_syncobj_array); ABI_FIELD(struct drm_syncobj_array, handles); ABI_FIELD(struct drm_syncobj_array, count_handles);
    ABI_STRUCT(struct drm_syncobj_timeline_array); ABI_FIELD(struct drm_syncobj_timeline_array, handles); ABI_FIELD(struct drm_syncobj_timeline_array, points); ABI_FIELD(struct drm_syncobj_timeline_array, count_handles); ABI_FIELD(struct drm_syncobj_timeline_array, flags);
    ABI_IOCTL(DRM_IOCTL_VERSION); ABI_IOCTL(DRM_IOCTL_GET_MAGIC); ABI_IOCTL(DRM_IOCTL_SET_VERSION); ABI_IOCTL(DRM_IOCTL_GEM_CLOSE); ABI_IOCTL(DRM_IOCTL_GET_CAP); ABI_IOCTL(DRM_IOCTL_SET_CLIENT_CAP); ABI_IOCTL(DRM_IOCTL_AUTH_MAGIC); ABI_IOCTL(DRM_IOCTL_SET_MASTER); ABI_IOCTL(DRM_IOCTL_DROP_MASTER); ABI_IOCTL(DRM_IOCTL_PRIME_HANDLE_TO_FD); ABI_IOCTL(DRM_IOCTL_PRIME_FD_TO_HANDLE); ABI_IOCTL(DRM_IOCTL_WAIT_VBLANK);
    ABI_IOCTL(DRM_IOCTL_MODE_GETRESOURCES); ABI_IOCTL(DRM_IOCTL_MODE_GETCRTC); ABI_IOCTL(DRM_IOCTL_MODE_SETCRTC); ABI_IOCTL(DRM_IOCTL_MODE_CURSOR); ABI_IOCTL(DRM_IOCTL_MODE_GETGAMMA); ABI_IOCTL(DRM_IOCTL_MODE_SETGAMMA); ABI_IOCTL(DRM_IOCTL_MODE_GETENCODER); ABI_IOCTL(DRM_IOCTL_MODE_GETCONNECTOR); ABI_IOCTL(DRM_IOCTL_MODE_GETPROPERTY); ABI_IOCTL(DRM_IOCTL_MODE_SETPROPERTY); ABI_IOCTL(DRM_IOCTL_MODE_GETPROPBLOB); ABI_IOCTL(DRM_IOCTL_MODE_GETFB); ABI_IOCTL(DRM_IOCTL_MODE_ADDFB); ABI_IOCTL(DRM_IOCTL_MODE_RMFB); ABI_IOCTL(DRM_IOCTL_MODE_PAGE_FLIP); ABI_IOCTL(DRM_IOCTL_MODE_DIRTYFB); ABI_IOCTL(DRM_IOCTL_MODE_CREATE_DUMB); ABI_IOCTL(DRM_IOCTL_MODE_MAP_DUMB); ABI_IOCTL(DRM_IOCTL_MODE_DESTROY_DUMB); ABI_IOCTL(DRM_IOCTL_MODE_GETPLANERESOURCES); ABI_IOCTL(DRM_IOCTL_MODE_GETPLANE); ABI_IOCTL(DRM_IOCTL_MODE_SETPLANE); ABI_IOCTL(DRM_IOCTL_MODE_ADDFB2); ABI_IOCTL(DRM_IOCTL_MODE_OBJ_GETPROPERTIES); ABI_IOCTL(DRM_IOCTL_MODE_OBJ_SETPROPERTY); ABI_IOCTL(DRM_IOCTL_MODE_CURSOR2); ABI_IOCTL(DRM_IOCTL_MODE_ATOMIC); ABI_IOCTL(DRM_IOCTL_MODE_CREATEPROPBLOB); ABI_IOCTL(DRM_IOCTL_MODE_DESTROYPROPBLOB); ABI_IOCTL(DRM_IOCTL_MODE_GETFB2);
    ABI_IOCTL(DRM_IOCTL_SYNCOBJ_CREATE); ABI_IOCTL(DRM_IOCTL_SYNCOBJ_DESTROY); ABI_IOCTL(DRM_IOCTL_SYNCOBJ_HANDLE_TO_FD); ABI_IOCTL(DRM_IOCTL_SYNCOBJ_FD_TO_HANDLE); ABI_IOCTL(DRM_IOCTL_SYNCOBJ_WAIT); ABI_IOCTL(DRM_IOCTL_SYNCOBJ_RESET); ABI_IOCTL(DRM_IOCTL_SYNCOBJ_SIGNAL); ABI_IOCTL(DRM_IOCTL_SYNCOBJ_TIMELINE_WAIT); ABI_IOCTL(DRM_IOCTL_SYNCOBJ_QUERY); ABI_IOCTL(DRM_IOCTL_SYNCOBJ_TRANSFER); ABI_IOCTL(DRM_IOCTL_SYNCOBJ_TIMELINE_SIGNAL); ABI_IOCTL(DRM_IOCTL_SYNCOBJ_EVENTFD);
    ABI_STRUCT(struct drm_virtgpu_map); ABI_FIELD(struct drm_virtgpu_map, offset); ABI_FIELD(struct drm_virtgpu_map, handle); ABI_FIELD(struct drm_virtgpu_map, pad);
    ABI_STRUCT(struct drm_virtgpu_execbuffer); ABI_FIELD(struct drm_virtgpu_execbuffer, flags); ABI_FIELD(struct drm_virtgpu_execbuffer, command); ABI_FIELD(struct drm_virtgpu_execbuffer, bo_handles); ABI_FIELD(struct drm_virtgpu_execbuffer, num_bo_handles); ABI_FIELD(struct drm_virtgpu_execbuffer, fence_fd); ABI_FIELD(struct drm_virtgpu_execbuffer, ring_idx); ABI_FIELD(struct drm_virtgpu_execbuffer, syncobj_stride); ABI_FIELD(struct drm_virtgpu_execbuffer, num_in_syncobjs); ABI_FIELD(struct drm_virtgpu_execbuffer, num_out_syncobjs); ABI_FIELD(struct drm_virtgpu_execbuffer, in_syncobjs); ABI_FIELD(struct drm_virtgpu_execbuffer, out_syncobjs);
    ABI_STRUCT(struct drm_virtgpu_getparam); ABI_FIELD(struct drm_virtgpu_getparam, param); ABI_FIELD(struct drm_virtgpu_getparam, value);
    ABI_STRUCT(struct drm_virtgpu_resource_create); ABI_FIELD(struct drm_virtgpu_resource_create, target); ABI_FIELD(struct drm_virtgpu_resource_create, bo_handle); ABI_FIELD(struct drm_virtgpu_resource_create, stride);
    ABI_STRUCT(struct drm_virtgpu_resource_info); ABI_FIELD(struct drm_virtgpu_resource_info, bo_handle); ABI_FIELD(struct drm_virtgpu_resource_info, blob_mem);
    ABI_STRUCT(struct drm_virtgpu_3d_box); ABI_FIELD(struct drm_virtgpu_3d_box, x); ABI_FIELD(struct drm_virtgpu_3d_box, d);
    ABI_STRUCT(struct drm_virtgpu_3d_transfer_to_host); ABI_FIELD(struct drm_virtgpu_3d_transfer_to_host, bo_handle); ABI_FIELD(struct drm_virtgpu_3d_transfer_to_host, box); ABI_FIELD(struct drm_virtgpu_3d_transfer_to_host, layer_stride);
    ABI_STRUCT(struct drm_virtgpu_3d_transfer_from_host); ABI_FIELD(struct drm_virtgpu_3d_transfer_from_host, bo_handle); ABI_FIELD(struct drm_virtgpu_3d_transfer_from_host, box); ABI_FIELD(struct drm_virtgpu_3d_transfer_from_host, layer_stride);
    ABI_STRUCT(struct drm_virtgpu_3d_wait); ABI_FIELD(struct drm_virtgpu_3d_wait, handle); ABI_FIELD(struct drm_virtgpu_3d_wait, flags);
    ABI_STRUCT(struct drm_virtgpu_get_caps); ABI_FIELD(struct drm_virtgpu_get_caps, cap_set_id); ABI_FIELD(struct drm_virtgpu_get_caps, addr); ABI_FIELD(struct drm_virtgpu_get_caps, size); ABI_FIELD(struct drm_virtgpu_get_caps, pad);
    ABI_IOCTL(DRM_IOCTL_VIRTGPU_MAP); ABI_IOCTL(DRM_IOCTL_VIRTGPU_EXECBUFFER); ABI_IOCTL(DRM_IOCTL_VIRTGPU_GETPARAM); ABI_IOCTL(DRM_IOCTL_VIRTGPU_RESOURCE_CREATE); ABI_IOCTL(DRM_IOCTL_VIRTGPU_RESOURCE_INFO); ABI_IOCTL(DRM_IOCTL_VIRTGPU_TRANSFER_FROM_HOST); ABI_IOCTL(DRM_IOCTL_VIRTGPU_TRANSFER_TO_HOST); ABI_IOCTL(DRM_IOCTL_VIRTGPU_WAIT); ABI_IOCTL(DRM_IOCTL_VIRTGPU_GET_CAPS);
}

static int failures;

static void result(const char *kind, const char *state, int err) {
    if (strcmp(state, "FAIL") == 0) failures++;
    printf("TK_GRAPHICS kind=%s state=%s errno=%d\n", kind, state, err);
}

static int open_drm(const char *prefix, int first, int last, char *path, size_t size) {
    for (int index = first; index <= last; ++index) {
        int written = snprintf(path, size, "/dev/dri/%s%d", prefix, index);
        if (written < 0 || (size_t)written >= size) return -1;
        int fd = open(path, O_RDWR | O_CLOEXEC);
        if (fd >= 0) return fd;
    }
    return -1;
}

static void resources(int fd) {
    struct drm_mode_card_res res;
    memset(&res, 0, sizeof(res));
    if (ioctl(fd, DRM_IOCTL_MODE_GETRESOURCES, &res) != 0) {
        result("drm.resources.phase1", "SKIP", errno); return;
    }
    __u32 crtcs[32], fbs[32], connectors[32], encoders[32];
    unsigned int nc = res.count_crtcs > 32 ? 32 : res.count_crtcs;
    unsigned int nf = res.count_fbs > 32 ? 32 : res.count_fbs;
    unsigned int nn = res.count_connectors > 32 ? 32 : res.count_connectors;
    unsigned int ne = res.count_encoders > 32 ? 32 : res.count_encoders;
    memset(crtcs, 0, sizeof(crtcs)); memset(fbs, 0, sizeof(fbs));
    memset(connectors, 0, sizeof(connectors)); memset(encoders, 0, sizeof(encoders));
    res.crtc_id_ptr = (uintptr_t)crtcs; res.fb_id_ptr = (uintptr_t)fbs;
    res.connector_id_ptr = (uintptr_t)connectors; res.encoder_id_ptr = (uintptr_t)encoders;
    res.count_crtcs = nc; res.count_fbs = nf; res.count_connectors = nn; res.count_encoders = ne;
    if (ioctl(fd, DRM_IOCTL_MODE_GETRESOURCES, &res) != 0) {
        result("drm.resources.phase2", "SKIP", errno); return;
    }
    printf("TK_GRAPHICS kind=drm.resources state=OK fbs=%u crtcs=%u connectors=%u encoders=%u\n",
           res.count_fbs, res.count_crtcs, res.count_connectors, res.count_encoders);
    if (res.count_crtcs && res.count_fbs) {
        struct drm_mode_crtc_page_flip flip = { .crtc_id = crtcs[0], .fb_id = fbs[0],
                                                 .flags = DRM_MODE_PAGE_FLIP_EVENT };
        if (ioctl(fd, DRM_IOCTL_MODE_PAGE_FLIP, &flip) == 0) {
            struct drm_event event;
            ssize_t n = read(fd, &event, sizeof(event));
            printf("TK_GRAPHICS kind=drm.page_flip_event state=OK read=%zd type=%u length=%u\n",
                   n, event.type, event.length);
        } else result("drm.page_flip_event", "SKIP", errno);
    } else result("drm.page_flip_event", "SKIP", ENODEV);
}

static void dumb_lifetime(int fd) {
    struct drm_mode_create_dumb dumb = { .width = 64, .height = 64, .bpp = 32 };
    if (ioctl(fd, DRM_IOCTL_MODE_CREATE_DUMB, &dumb) != 0) {
        result("drm.dumb_create", "SKIP", errno); return;
    }
    struct drm_mode_map_dumb map = { .handle = dumb.handle };
    if (ioctl(fd, DRM_IOCTL_MODE_MAP_DUMB, &map) != 0) {
        result("drm.dumb_map", "FAIL", errno); return;
    }
    void *memory = mmap(NULL, dumb.size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, (off_t)map.offset);
    if (memory == MAP_FAILED) { result("drm.gem_mmap", "FAIL", errno); return; }
    ((volatile unsigned char *)memory)[0] = 0x5a;
    if (munmap(memory, dumb.size) != 0) { result("drm.gem_munmap", "FAIL", errno); return; }
    struct drm_mode_destroy_dumb destroy = { .handle = dumb.handle };
    if (ioctl(fd, DRM_IOCTL_MODE_DESTROY_DUMB, &destroy) != 0) { result("drm.dumb_destroy", "FAIL", errno); return; }
    printf("TK_GRAPHICS kind=drm.dumb_lifetime state=OK size=%" PRIu64 " pitch=%u\n",
           (uint64_t)dumb.size, dumb.pitch);
    memset(&dumb, 0, sizeof(dumb));
    dumb.width = 64; dumb.height = 64; dumb.bpp = 32;
    if (ioctl(fd, DRM_IOCTL_MODE_CREATE_DUMB, &dumb) != 0) { result("drm.gem_close_create", "FAIL", errno); return; }
    struct drm_gem_close close_handle = { .handle = dumb.handle };
    if (ioctl(fd, DRM_IOCTL_GEM_CLOSE, &close_handle) != 0) { result("drm.gem_close", "FAIL", errno); return; }
    memset(&map, 0, sizeof(map)); map.handle = dumb.handle;
    if (ioctl(fd, DRM_IOCTL_MODE_MAP_DUMB, &map) == 0) {
        result("drm.gem_close_lifetime", "FAIL", 0); return;
    }
    printf("TK_GRAPHICS kind=drm.gem_close_lifetime state=OK\n");
}

/* Validate dispatch type checking, capability values, and client-name
 * validation against the Linux UAPI.  This is behavior, not just layout. */
static void ioctl_semantics(int fd)
{
    struct drm_get_cap cap = { .capability = DRM_CAP_TIMESTAMP_MONOTONIC };
    unsigned long foreign = _IOWR('x', _IOC_NR(DRM_IOCTL_GET_CAP), struct drm_get_cap);
    if (ioctl(fd, foreign, &cap) != -1 || errno != ENOTTY) {
        result("drm.ioctl_type", "FAIL", errno);
        return;
    }

    cap.value = 0xdeadbeefcafebabeULL;
    if (ioctl(fd, DRM_IOCTL_GET_CAP, &cap) != 0 || cap.value != 1) {
        result("drm.getcap", "FAIL", errno);
        return;
    }
    struct drm_get_cap prime = { .capability = DRM_CAP_PRIME, .value = 0xdeadbeefcafebabeULL };
    if (ioctl(fd, DRM_IOCTL_GET_CAP, &prime) != 0 ||
        prime.value != (DRM_PRIME_CAP_IMPORT | DRM_PRIME_CAP_EXPORT)) {
        result("drm.getcap_prime", "FAIL", errno);
        return;
    }
    struct drm_get_cap unknown = { .capability = 0xffffffffU, .value = 0xdeadbeefcafebabeULL };
    if (ioctl(fd, DRM_IOCTL_GET_CAP, &unknown) != -1 || errno != EINVAL) {
        result("drm.getcap_unknown", "FAIL", errno);
        return;
    }

    char first[] = "drm-uapi-oracle";
    struct drm_set_client_name set = {
        .name_len = strlen(first),
        .name = (uintptr_t)first,
    };
    if (ioctl(fd, DRM_IOCTL_SET_CLIENT_NAME, &set) != 0) {
        result("drm.client_name", "FAIL", errno);
        return;
    }
    char too_long[DRM_CLIENT_NAME_MAX_LEN + 2];
    memset(too_long, 'x', sizeof(too_long) - 1);
    too_long[sizeof(too_long) - 1] = 0;
    set.name_len = DRM_CLIENT_NAME_MAX_LEN + 1;
    set.name = (uintptr_t)too_long;
    if (ioctl(fd, DRM_IOCTL_SET_CLIENT_NAME, &set) != -1 || errno != EINVAL) {
        result("drm.client_name_invalid", "FAIL", errno);
        return;
    }
    set.name_len = strlen(first);
    set.name = 1;
    if (ioctl(fd, DRM_IOCTL_SET_CLIENT_NAME, &set) != -1 || errno != EFAULT) {
        result("drm.client_name_fault", "FAIL", errno);
        return;
    }
    char second[] = "drm-uapi-oracle-2";
    set.name_len = strlen(second);
    set.name = (uintptr_t)second;
    if (ioctl(fd, DRM_IOCTL_SET_CLIENT_NAME, &set) != 0) {
        result("drm.client_name_replace", "FAIL", errno);
        return;
    }
    printf("TK_GRAPHICS kind=drm.ioctl_semantics state=OK\n");
}

/* Exercise the VirtGPU input-fence paths with a real pending fence.  Six
 * 16 MiB transfers are queued first, then an EXECBUFFER output fence is
 * created behind them, so the input wait remains pending while the timer
 * fires.  The no-SA_RESTART case must return EINTR; the SA_RESTART case must
 * survive signal delivery and complete once the fence signals. */
static volatile sig_atomic_t alarm_count;
static volatile sig_atomic_t alarm_in_call;
static volatile sig_atomic_t alarm_restart;

static void alarm_handler(int sig)
{
    (void)sig;
    if (!alarm_in_call)
        return;
    alarm_count++;
    /* A fence that never completes must not hang the probe.  After roughly
     * half a second, clear SA_RESTART so the next delivery turns the wait into
     * EINTR and the caller can report a bounded failure. */
    if (alarm_restart && alarm_count >= 5000) {
        struct sigaction sa;
        memset(&sa, 0, sizeof(sa));
        sa.sa_handler = alarm_handler;
        sigemptyset(&sa.sa_mask);
        (void)sigaction(SIGALRM, &sa, NULL);
    }
}

static int install_alarm_handler(int restart)
{
    struct sigaction sa;
    memset(&sa, 0, sizeof(sa));
    sa.sa_handler = alarm_handler;
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = restart ? SA_RESTART : 0;
    alarm_restart = restart;
    return sigaction(SIGALRM, &sa, NULL);
}

static long monotonic_milliseconds(void)
{
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0)
        return 0;
    return (long)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static int virtgpu_exec_out_fence(int fd, int *out_fd)
{
    uint32_t command = 0;
    struct drm_virtgpu_execbuffer request = {
        .flags = VIRTGPU_EXECBUF_FENCE_FD_OUT,
        .size = sizeof(command),
        .command = (uintptr_t)&command,
        .fence_fd = -1,
    };
    if (ioctl(fd, DRM_IOCTL_VIRTGPU_EXECBUFFER, &request) != 0)
        return -1;
    *out_fd = request.fence_fd;
    return 0;
}

static int virtgpu_exec_input(int fd, int fence_fd, uint32_t syncobj)
{
    uint32_t command = 0;
    struct drm_virtgpu_execbuffer request = {
        .size = sizeof(command),
        .command = (uintptr_t)&command,
    };
    struct drm_virtgpu_execbuffer_syncobj descriptor;
    if (fence_fd >= 0) {
        request.flags = VIRTGPU_EXECBUF_FENCE_FD_IN;
        request.fence_fd = fence_fd;
    } else {
        memset(&descriptor, 0, sizeof(descriptor));
        descriptor.handle = syncobj;
        request.syncobj_stride = sizeof(descriptor);
        request.num_in_syncobjs = 1;
        request.in_syncobjs = (uintptr_t)&descriptor;
    }
    return ioctl(fd, DRM_IOCTL_VIRTGPU_EXECBUFFER, &request);
}

static int virtgpu_queue_transfer(int fd, uint32_t handle)
{
    struct drm_virtgpu_3d_transfer_to_host transfer = {
        .bo_handle = handle,
        .box = { .x = 0, .y = 0, .z = 0, .w = 2048, .h = 2048, .d = 1 },
        .level = 0,
        .offset = 0,
    };
    return ioctl(fd, DRM_IOCTL_VIRTGPU_TRANSFER_TO_HOST, &transfer);
}

/* 1: expected restart behavior observed, 0: no interruptible attempt, -1: setup unavailable. */
static int virtgpu_input_interrupt_case(int fd, int sync_file, int restart,
                                        uint32_t handle)
{
    for (int attempt = 0; attempt < 8; attempt++) {
        int out_fd = -1;
        uint32_t syncobj = 0;
        struct drm_syncobj_create create = { .flags = 0 };
        struct drm_syncobj_handle import = { .handle = 0, .flags = DRM_SYNCOBJ_FD_TO_HANDLE_FLAGS_IMPORT_SYNC_FILE, .fd = -1 };
        struct drm_syncobj_destroy destroy = { 0 };

        if (!sync_file && ioctl(fd, DRM_IOCTL_SYNCOBJ_CREATE, &create) != 0)
            return -1;
        int queued = 0;
        for (int i = 0; i < 6; i++) {
            if (virtgpu_queue_transfer(fd, handle) != 0)
                break;
            queued++;
        }
        if (queued != 6 || virtgpu_exec_out_fence(fd, &out_fd) != 0)
            return -1;
        if (!sync_file) {
            import.handle = create.handle;
            import.fd = out_fd;
            if (ioctl(fd, DRM_IOCTL_SYNCOBJ_FD_TO_HANDLE, &import) != 0) {
                destroy.handle = create.handle;
                (void)ioctl(fd, DRM_IOCTL_SYNCOBJ_DESTROY, &destroy);
                close(out_fd);
                return -1;
            }
            syncobj = import.handle;
        }

        alarm_count = 0;
        alarm_in_call = 1;
        struct itimerval timer;
        memset(&timer, 0, sizeof(timer));
        timer.it_value.tv_usec = 100;
        timer.it_interval.tv_usec = 100;
        long start = monotonic_milliseconds();
        (void)setitimer(ITIMER_REAL, &timer, NULL);
        int ret = virtgpu_exec_input(fd, sync_file ? out_fd : -1, syncobj);
        int saved_errno = errno;
        long elapsed = monotonic_milliseconds() - start;
        memset(&timer, 0, sizeof(timer));
        (void)setitimer(ITIMER_REAL, &timer, NULL);
        alarm_in_call = 0;
        int signals = alarm_count;

        if (!sync_file) {
            destroy.handle = syncobj;
            (void)ioctl(fd, DRM_IOCTL_SYNCOBJ_DESTROY, &destroy);
        }
        close(out_fd);

        if (!restart) {
            if (ret < 0 && saved_errno == EINTR && signals > 0)
                return 1;
            if (ret >= 0)
                continue;
            return -1;
        }
        if (ret == 0 && signals >= 1 && elapsed >= 1)
            return 1;
        if (ret == 0)
            continue;
        if (saved_errno == EINTR)
            continue;
        errno = saved_errno;
        return -1;
    }
    return 0;
}

static const char *resource_stage;

static int create_render_resource(int fd, uint32_t *bo)
{
    resource_stage = "resource_create";
    struct drm_virtgpu_resource_create create = {
        .target = 2,
        .format = 2,
        .bind = 6,
        .width = 2048,
        .height = 2048,
        .depth = 1,
        .array_size = 1,
        .size = 2048 * 2048 * 4,
        .stride = 2048 * 4,
    };
    if (ioctl(fd, DRM_IOCTL_VIRTGPU_RESOURCE_CREATE, &create) != 0)
        return -1;
    resource_stage = "map";
    struct drm_virtgpu_map map = { .handle = create.bo_handle };
    if (ioctl(fd, DRM_IOCTL_VIRTGPU_MAP, &map) != 0) {
        struct drm_gem_close close_bo = { .handle = create.bo_handle };
        (void)ioctl(fd, DRM_IOCTL_GEM_CLOSE, &close_bo);
        return -1;
    }
    resource_stage = "mmap";
    void *memory = mmap(NULL, create.size, PROT_READ | PROT_WRITE, MAP_SHARED,
                        fd, (off_t)map.offset);
    if (memory == MAP_FAILED) {
        struct drm_gem_close close_bo = { .handle = create.bo_handle };
        (void)ioctl(fd, DRM_IOCTL_GEM_CLOSE, &close_bo);
        return -1;
    }
    memset(memory, 0x5a, create.size);
    munmap(memory, create.size);
    *bo = create.bo_handle;
    return 0;
}

static void execbuf_interrupt(int fd)
{
    uint64_t features = 0;
    struct drm_virtgpu_getparam params = {
        .param = VIRTGPU_PARAM_3D_FEATURES,
        .value = (uintptr_t)&features,
    };
    uint32_t bo = 0;
    if (ioctl(fd, DRM_IOCTL_VIRTGPU_GETPARAM, &params) != 0 || features == 0) {
        printf("TK_GRAPHICS kind=drm.execbuf_eintr state=SKIP errno=%d stage=getparam features=%llu\n",
               errno, (unsigned long long)features);
        return;
    }
    if (create_render_resource(fd, &bo) != 0) {
        printf("TK_GRAPHICS kind=drm.execbuf_eintr state=SKIP errno=%d stage=%s\n",
               errno, resource_stage ? resource_stage : "?");
        return;
    }
    if (install_alarm_handler(0) != 0) {
        result("drm.execbuf_eintr", "FAIL", errno);
        goto out;
    }

    int sync_file_eintr = virtgpu_input_interrupt_case(fd, 1, 0, bo);
    int syncobj_eintr = virtgpu_input_interrupt_case(fd, 0, 0, bo);
    if (sync_file_eintr < 0 || syncobj_eintr < 0) {
        result("drm.execbuf_eintr", "FAIL", errno);
        goto out;
    }
    if (install_alarm_handler(1) != 0) {
        result("drm.execbuf_eintr", "FAIL", errno);
        goto out;
    }
    int sync_file_restart = virtgpu_input_interrupt_case(fd, 1, 1, bo);
    int syncobj_restart = virtgpu_input_interrupt_case(fd, 0, 1, bo);
    if (sync_file_eintr != 1 || syncobj_eintr != 1 || sync_file_restart != 1 ||
        syncobj_restart != 1) {
        printf("TK_GRAPHICS kind=drm.execbuf_case values sync_file_eintr=%d "
               "syncobj_eintr=%d sync_file_restart=%d syncobj_restart=%d\n",
               sync_file_eintr, syncobj_eintr, sync_file_restart, syncobj_restart);
        result("drm.execbuf_eintr", "FAIL", 0);
        goto out;
    }
    printf("TK_GRAPHICS kind=drm.execbuf_eintr state=OK sync_file_eintr=1 "
           "syncobj_eintr=1 sync_file_restart=1 syncobj_restart=1\n");

out:
    (void)install_alarm_handler(0);
    {
        struct sigaction sa;
        memset(&sa, 0, sizeof(sa));
        sa.sa_handler = SIG_DFL;
        (void)sigaction(SIGALRM, &sa, NULL);
    }
    {
        struct drm_gem_close close_bo = { .handle = bo };
        (void)ioctl(fd, DRM_IOCTL_GEM_CLOSE, &close_bo);
    }
}

/* Strict opt-in exercise of the dma-buf synchronization path ANV requires.
 * No GPU batch, display commit, or native hardware access is submitted. */
static int dma_buf_sync(void) {
    char path[64];
    int card = open_drm("card", 0, 15, path, sizeof(path));
    int dmabuf = -1, syncfd = -1, syncfd2 = -1, mergedfd = -1;
    int other = -1, failed = 1, probe_fd = -1, after_fd = -1;
    void *readonly_merge_page = MAP_FAILED;
    struct drm_mode_create_dumb dumb = { .width = 64, .height = 64, .bpp = 32 };
    if (card < 0) { result("drm.dmabuf_sync.card", "FAIL", errno); return 1; }
    if (ioctl(card, DRM_IOCTL_MODE_CREATE_DUMB, &dumb) != 0) {
        result("drm.dmabuf_sync.create", "FAIL", errno); goto out;
    }
    struct drm_prime_handle prime = { .handle = dumb.handle, .flags = DRM_CLOEXEC | DRM_RDWR, .fd = -1 };
    if (ioctl(card, DRM_IOCTL_PRIME_HANDLE_TO_FD, &prime) != 0 || prime.fd < 0) {
        result("drm.dmabuf_sync.prime", "FAIL", errno); goto out;
    }
    dmabuf = prime.fd;
    struct dma_buf_export_sync_file export = { .flags = DMA_BUF_SYNC_RW, .fd = -1 };
    if (ioctl(dmabuf, DMA_BUF_IOCTL_EXPORT_SYNC_FILE, &export) != 0 || export.fd < 0) {
        result("drm.dmabuf_sync.export", "FAIL", errno); goto out;
    }
    syncfd = export.fd;
    int fdflags = fcntl(syncfd, F_GETFD);
    if (fdflags < 0 || !(fdflags & FD_CLOEXEC)) {
        result("drm.dmabuf_sync.cloexec", "FAIL", errno); goto out;
    }
    struct pollfd pollfd = { .fd = syncfd, .events = POLLIN };
    if (poll(&pollfd, 1, 0) != 1 || !(pollfd.revents & POLLIN)) {
        result("drm.dmabuf_sync.poll", "FAIL", errno); goto out;
    }
    struct dma_buf_export_sync_file export2 = { .flags = DMA_BUF_SYNC_RW, .fd = -1 };
    if (ioctl(dmabuf, DMA_BUF_IOCTL_EXPORT_SYNC_FILE, &export2) != 0 || export2.fd < 0) {
        result("drm.dmabuf_sync.export2", "FAIL", errno); goto out;
    }
    syncfd2 = export2.fd;
    struct sync_merge_data merge = { .fd2 = syncfd2, .fence = -1 };
    memset(merge.name, 'X', sizeof(merge.name));
    if (ioctl(syncfd, SYNC_IOC_MERGE, &merge) != 0 || merge.fence < 0) {
        result("drm.dmabuf_sync.merge", "FAIL", errno); goto out;
    }
    mergedfd = merge.fence;
    if (merge.name[sizeof(merge.name) - 1] != '\0') {
        result("drm.dmabuf_sync.merge_name_termination", "FAIL", 0); goto out;
    }
    fdflags = fcntl(mergedfd, F_GETFD);
    if (fdflags < 0 || !(fdflags & FD_CLOEXEC)) {
        result("drm.dmabuf_sync.merge_cloexec", "FAIL", errno); goto out;
    }
    pollfd.fd = mergedfd;
    pollfd.revents = 0;
    if (poll(&pollfd, 1, 0) != 1 || !(pollfd.revents & POLLIN)) {
        result("drm.dmabuf_sync.merge_signaled", "FAIL", errno); goto out;
    }
    printf("TK_GRAPHICS kind=drm.dmabuf_sync.merge state=OK sources=2 cloexec=1 signaled=1 name_terminated=1\n");

    struct sync_merge_data bad_merge = { .fd2 = -1, .fence = -1 };
    errno = 0;
    if (ioctl(syncfd, SYNC_IOC_MERGE, &bad_merge) != -1 || errno != ENOENT) {
        result("drm.dmabuf_sync.merge_badfd", "FAIL", errno); goto out;
    }
    bad_merge.fd2 = syncfd2;
    bad_merge.flags = 1;
    errno = 0;
    if (ioctl(syncfd, SYNC_IOC_MERGE, &bad_merge) != -1 || errno != EINVAL) {
        result("drm.dmabuf_sync.merge_flags", "FAIL", errno); goto out;
    }
    bad_merge.flags = 0;
    bad_merge.pad = 1;
    errno = 0;
    if (ioctl(syncfd, SYNC_IOC_MERGE, &bad_merge) != -1 || errno != EINVAL) {
        result("drm.dmabuf_sync.merge_pad", "FAIL", errno); goto out;
    }

    /* copy_from_user must succeed while copy_to_user faults. A reserved
     * output fd is rolled back, so the next open must reuse its number. */
    long page_size = sysconf(_SC_PAGESIZE);
    if (page_size <= 0) { result("drm.dmabuf_sync.merge_fault_pagesize", "FAIL", errno); goto out; }
    readonly_merge_page = mmap(NULL, (size_t)page_size, PROT_READ | PROT_WRITE,
                               MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (readonly_merge_page == MAP_FAILED) {
        result("drm.dmabuf_sync.merge_fault_map", "FAIL", errno); goto out;
    }
    struct sync_merge_data *faulting_merge = readonly_merge_page;
    *faulting_merge = (struct sync_merge_data) { .fd2 = syncfd2, .fence = -1 };
    if (mprotect(readonly_merge_page, (size_t)page_size, PROT_READ) != 0) {
        result("drm.dmabuf_sync.merge_fault_protect", "FAIL", errno); goto out;
    }
    probe_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
    if (probe_fd < 0) { result("drm.dmabuf_sync.merge_fault_probe", "FAIL", errno); goto out; }
    if (close(probe_fd) != 0) { probe_fd = -1; result("drm.dmabuf_sync.merge_fault_probe_close", "FAIL", errno); goto out; }
    errno = 0;
    if (ioctl(syncfd, SYNC_IOC_MERGE, faulting_merge) != -1 || errno != EFAULT) {
        result("drm.dmabuf_sync.merge_copyout_fault", "FAIL", errno); goto out;
    }
    after_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
    if (after_fd != probe_fd) {
        result("drm.dmabuf_sync.merge_fault_fd_rollback", "FAIL", errno); goto out;
    }
    close(after_fd);
    after_fd = -1;
    probe_fd = -1;
    munmap(readonly_merge_page, (size_t)page_size);
    readonly_merge_page = MAP_FAILED;

    struct dma_buf_import_sync_file import = { .flags = DMA_BUF_SYNC_RW, .fd = syncfd };
    if (ioctl(dmabuf, DMA_BUF_IOCTL_IMPORT_SYNC_FILE, &import) != 0) {
        result("drm.dmabuf_sync.import", "FAIL", errno); goto out;
    }
    const unsigned invalid_flags[] = { 0, 4, DMA_BUF_SYNC_RW | 4 };
    for (size_t i = 0; i < sizeof(invalid_flags) / sizeof(invalid_flags[0]); ++i) {
        struct dma_buf_export_sync_file bad_export = { .flags = invalid_flags[i], .fd = -1 };
        struct dma_buf_import_sync_file bad_import = { .flags = invalid_flags[i], .fd = syncfd };
        errno = 0;
        if (ioctl(dmabuf, DMA_BUF_IOCTL_EXPORT_SYNC_FILE, &bad_export) != -1 || errno != EINVAL) {
            result("drm.dmabuf_sync.export_flags", "FAIL", errno); goto out;
        }
        errno = 0;
        if (ioctl(dmabuf, DMA_BUF_IOCTL_IMPORT_SYNC_FILE, &bad_import) != -1 || errno != EINVAL) {
            result("drm.dmabuf_sync.import_flags", "FAIL", errno); goto out;
        }
    }
    import.fd = -1;
    errno = 0;
    if (ioctl(dmabuf, DMA_BUF_IOCTL_IMPORT_SYNC_FILE, &import) != -1 || errno != EINVAL) {
        result("drm.dmabuf_sync.badfd", "FAIL", errno); goto out;
    }
    other = open("/dev/null", O_RDONLY | O_CLOEXEC);
    if (other < 0) { result("drm.dmabuf_sync.other_fd", "FAIL", errno); goto out; }
    import.fd = other;
    errno = 0;
    if (ioctl(dmabuf, DMA_BUF_IOCTL_IMPORT_SYNC_FILE, &import) != -1 || errno != EINVAL) {
        result("drm.dmabuf_sync.wrong_fd_type", "FAIL", errno); goto out;
    }
    bad_merge.fd2 = other;
    bad_merge.pad = 0;
    errno = 0;
    if (ioctl(syncfd, SYNC_IOC_MERGE, &bad_merge) != -1 || errno != ENOENT) {
        result("drm.dmabuf_sync.merge_wrong_fd_type", "FAIL", errno); goto out;
    }
    failed = 0;
out:
    if (after_fd >= 0) close(after_fd);
    if (probe_fd >= 0) close(probe_fd);
    if (readonly_merge_page != MAP_FAILED) munmap(readonly_merge_page, (size_t)sysconf(_SC_PAGESIZE));
    if (other >= 0) close(other);
    if (mergedfd >= 0) close(mergedfd);
    if (syncfd2 >= 0) close(syncfd2);
    if (syncfd >= 0) close(syncfd);
    if (dmabuf >= 0) close(dmabuf);
    if (dumb.handle) {
        struct drm_mode_destroy_dumb destroy = { .handle = dumb.handle };
        if (ioctl(card, DRM_IOCTL_MODE_DESTROY_DUMB, &destroy) != 0) failed = 1;
    }
    close(card);
    if (!failed) puts("TK_GRAPHICS kind=drm.dmabuf_sync state=OK export=cloexec_signaled merge=two_sync_files_cloexec_signaled_name_terminated import=checked negatives=checked copyout_rollback=checked gpu_submission=none");
    return failed;
}

int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "--dma-buf-sync") == 0) return dma_buf_sync();
    if (argc != 1) { fputs("usage: drm-uapi-oracle [--dma-buf-sync]\n", stderr); return 2; }

    char path[64];
    abi_oracle();
    printf("TK_GRAPHICS kind=drm.uapi state=OK card_res=%zu create_dumb=%zu map_dumb=%zu gem_close=%zu page_flip=%zu event=%zu flip_event=%zu getresources=0x%lx create=0x%lx map=0x%lx destroy=0x%lx gem_close_ioctl=0x%lx page_flip_ioctl=0x%lx\n",
           sizeof(struct drm_mode_card_res), sizeof(struct drm_mode_create_dumb), sizeof(struct drm_mode_map_dumb), sizeof(struct drm_gem_close), sizeof(struct drm_mode_crtc_page_flip), sizeof(struct drm_event), sizeof(struct drm_event_vblank),
           (unsigned long)DRM_IOCTL_MODE_GETRESOURCES, (unsigned long)DRM_IOCTL_MODE_CREATE_DUMB, (unsigned long)DRM_IOCTL_MODE_MAP_DUMB, (unsigned long)DRM_IOCTL_MODE_DESTROY_DUMB, (unsigned long)DRM_IOCTL_GEM_CLOSE, (unsigned long)DRM_IOCTL_MODE_PAGE_FLIP);
    int card = open_drm("card", 0, 15, path, sizeof(path));
    if (card < 0) result("drm.card", "SKIP", errno); else { printf("TK_GRAPHICS kind=drm.card state=OK node=card\n"); resources(card); dumb_lifetime(card); ioctl_semantics(card); }
    int render = open_drm("renderD", 128, 143, path, sizeof(path));
    if (render < 0) result("drm.render", "SKIP", errno); else { printf("TK_GRAPHICS kind=drm.render state=OK node=render\n"); execbuf_interrupt(render); close(render); }
    if (card >= 0) close(card);
    return failures == 0 ? 0 : 1;
}
