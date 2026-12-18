#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include "libretro.h"

static unsigned polls, videos, audio_frames, individual_audio, no_game, pixel, maps, clear_maps, achievement_off;
static uint8_t* mapped;
static const struct retro_controller_description *controls;
static struct retro_disk_control_ext_callback disk;
static const struct retro_subsystem_rom_info *roles;
static unsigned option_registration, mask_reads, rumble_calls, disk_registrations;
static bool option_dirty;
static const char *selected_speed = "normal";
static bool reject_pixel, hardware_active;
static unsigned hardware_frames, duplicate_frames;
static uint32_t expected_color = 0x00200001;

static bool rumble(unsigned port, enum retro_rumble_effect effect, uint16_t strength) {
    assert(port==0 && effect==RETRO_RUMBLE_STRONG && strength==1234);
    rumble_calls++;
    return true;
}
static uintptr_t fixture_fbo(void) { return 123; }
static bool environment(unsigned command, void *data) {
    switch (command) {
    case RETRO_ENVIRONMENT_SET_SUPPORT_NO_GAME:
        assert(*(const bool*)data); no_game++; return true;
    case RETRO_ENVIRONMENT_SET_PIXEL_FORMAT:
        assert(*(const enum retro_pixel_format*)data == RETRO_PIXEL_FORMAT_XRGB8888);
        pixel++; return !reject_pixel;
    case RETRO_ENVIRONMENT_GET_CAN_DUPE:
        *(bool*)data=true; return true;
    case RETRO_ENVIRONMENT_SET_SERIALIZATION_QUIRKS:
        assert((*(const uint64_t*)data & RETRO_SERIALIZATION_QUIRK_CORE_VARIABLE_SIZE)!=0);
        return true;
    case RETRO_ENVIRONMENT_SET_HW_RENDER: {
        struct retro_hw_render_callback *hw=data;
        assert(hw->context_type==RETRO_HW_CONTEXT_OPENGL_CORE && hw->context_reset);
        assert(hw->version_major==3 && hw->version_minor==3 && hw->depth && hw->bottom_left_origin);
        assert(!hw->cache_context && !hw->context_destroy && hw->debug_context);
        hw->get_current_framebuffer=fixture_fbo;
        hardware_active=true;
        return true;
    }
    case RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION:
        *(unsigned*)data=2; return true;
    case RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2: {
        const struct retro_core_options_v2 *o=data;
        assert(o->categories && strcmp(o->categories[0].key, "system")==0 && !o->categories[1].key);
        assert(o->definitions && strcmp(o->definitions[0].key, "rkabi_speed")==0 && !o->definitions[1].key);
        assert(strcmp(o->definitions[0].default_value,"normal")==0);
        assert(strcmp(o->definitions[0].values[1].value,"fast")==0);
        option_registration++;
        return false; /* Accepted, but no categories UI. Do not fall back. */
    }
    case RETRO_ENVIRONMENT_SET_VARIABLES:
    case RETRO_ENVIRONMENT_SET_CORE_OPTIONS:
        assert(!"Unexpected v2 fallback"); return false;
    case RETRO_ENVIRONMENT_GET_VARIABLE: {
        struct retro_variable *v=data;
        assert(strcmp(v->key, "rkabi_speed")==0);
        v->value=selected_speed;
        return true;
    }
    case RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE:
        *(bool*)data=option_dirty; option_dirty=false; return true;
    case RETRO_ENVIRONMENT_SET_INPUT_DESCRIPTORS: {
        const struct retro_input_descriptor *d=data;
        assert(d[0].device==RETRO_DEVICE_JOYPAD && strcmp(d[0].description,"Fixture button")==0);
        assert(!d[1].description);
        return true;
    }
    case RETRO_ENVIRONMENT_SET_SUBSYSTEM_INFO: {
        const struct retro_subsystem_info *subsystem=data;
        assert(subsystem[0].id==23 && subsystem[0].num_roms==2 && !subsystem[1].desc);
        roles=subsystem[0].roms;
        return true;
    }
    case RETRO_ENVIRONMENT_SET_CONTROLLER_INFO: {
        const struct retro_controller_info *c=data;
        assert(c[0].num_types==1 && !c[1].types);
        controls=c[0].types; /* RetroArch retains this nested pointer. */
        return true;
    }
    case RETRO_ENVIRONMENT_GET_INPUT_BITMASKS:
        assert(!data); return true;
    case RETRO_ENVIRONMENT_GET_RUMBLE_INTERFACE:
        ((struct retro_rumble_interface*)data)->set_rumble_state=rumble;
        return true;
    case RETRO_ENVIRONMENT_GET_DISK_CONTROL_INTERFACE_VERSION:
        *(unsigned*)data=1;
        return true;
    case RETRO_ENVIRONMENT_SET_DISK_CONTROL_EXT_INTERFACE:
        disk=*(const struct retro_disk_control_ext_callback*)data;
        disk_registrations++;
        return true;
    case RETRO_ENVIRONMENT_SET_MEMORY_MAPS: {
        const struct retro_memory_map *m = data;
        if(!m->num_descriptors) { assert(!m->descriptors); clear_maps++; mapped=NULL; return true; }
        assert(m->num_descriptors==2 && m->descriptors);
        assert(m->descriptors[1].start==0x2000 && m->descriptors[1].len==8);
        assert(m->descriptors[0].start==0x1000 && m->descriptors[0].len==16);
        assert(m->descriptors[0].flags==0 && m->descriptors[0].offset==0);
        mapped=m->descriptors[0].ptr;
        assert(mapped && retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM)==mapped);
        assert(retro_get_memory_size(RETRO_MEMORY_SYSTEM_RAM)==16);
        assert(retro_get_memory_size(0x100)==8);
        maps++;
        return true;
    }
    case RETRO_ENVIRONMENT_SET_SUPPORT_ACHIEVEMENTS:
        assert(!*(const bool*)data); achievement_off++; return true;
    default: return false;
    }
}
static void video(const void* data,unsigned w,unsigned h,size_t pitch) {
    if(hardware_active) {
        assert(w==2 && h==2 && pitch==0);
        if(data==RETRO_HW_FRAME_BUFFER_VALID) hardware_frames++;
        else { assert(data==NULL); duplicate_frames++; }
        return;
    }
    const uint32_t *p=data;
    assert(w==2&&h==2&&pitch==8);
    assert(p[0]==expected_color && p[1]==0x0000ff00 && p[2]==0x000000ff && p[3]==0x00ffffff);
    videos++;
}
static size_t audio_batch(const int16_t *data,size_t frames) {
    assert(frames==2 && data[0]==-123 && data[1]==456 && data[2]==789 && data[3]==-987);
    audio_frames+=(unsigned)frames;return frames;
}
static void audio_sample(int16_t left,int16_t right) {
    if (individual_audio%2==0) { assert(left==-123&&right==456); }
    else { assert(left==789&&right==-987); }
    individual_audio++;
}
static void poll(void){polls++;}
static int16_t input(unsigned port,unsigned device,unsigned index,unsigned id) {
    if (port!=0) return 0;
    if (device==RETRO_DEVICE_JOYPAD&&index==0&&id==RETRO_DEVICE_ID_JOYPAD_MASK) {
        mask_reads++;
        return (int16_t)-32767; /* bits 15 and 0 */
    }
    if (device==RETRO_DEVICE_ANALOG&&index==0&&id==0)return -2700;
    return 0;
}
static uint32_t frame(const uint8_t *ram) {
    return (uint32_t)ram[0] | ((uint32_t)ram[1]<<8)|((uint32_t)ram[2]<<16)|((uint32_t)ram[3]<<24);
}
int main(void) {
    assert(retro_api_version()==RETRO_API_VERSION);
    struct retro_system_info info={0};
    struct retro_system_av_info av={0};
    retro_get_system_info(&info);
    assert(strcmp(info.library_name,"RetroKit Rust ABI Test")==0 && !info.need_fullpath);
    retro_get_system_av_info(&av);
    assert(av.geometry.base_width==2 && av.geometry.base_height==2 && av.timing.fps==60.0 && av.timing.sample_rate==48000.0);
    retro_set_environment(environment);
    retro_set_input_poll(poll);
    retro_set_input_state(input);
    retro_set_video_refresh(video);
    retro_set_audio_sample(audio_sample);
    retro_set_audio_sample_batch(audio_batch);
    retro_init();
    assert(option_registration==1 && disk_registrations==1);
    assert(controls && controls[0].id==RETRO_DEVICE_JOYPAD && strcmp(controls[0].desc,"Fixture pad")==0);
    assert(roles && roles[0].required && !roles[1].required && roles[1].need_fullpath);
    assert(strcmp(roles[0].memory[0].extension,"srm")==0 && roles[0].memory[0].type==0x100);
    assert(disk.set_initial_image(1,"second.rkabi"));
    reject_pixel=true;
    assert(!retro_load_game(NULL) && retro_get_memory_size(0)==0);
    reject_pixel=false;
    struct retro_game_info bad={0};
    bad.data="BAD";bad.size=3;
    assert(!retro_load_game(&bad) && maps==0);
    assert(retro_load_game(NULL) && no_game==1 && pixel==3 && maps==1 && achievement_off==1);
    assert(!retro_load_game(NULL));
    assert(disk.get_num_images()==2 && disk.get_image_index()==1 && !disk.get_eject_state());
    assert(!disk.set_initial_image(0,"first.rkabi") && !disk.set_image_index(0));
    assert(disk.set_eject_state(true) && disk.set_image_index(0) && disk.set_eject_state(false));
    char name[32]="untouched";
    assert(!disk.get_image_path(1,name,3) && strcmp(name,"untouched")==0);
    assert(disk.get_image_path(1,name,sizeof name) && strcmp(name,"second.rkabi")==0);
    assert(disk.get_image_label(0,name,sizeof name) && strcmp(name,"First")==0);
    uint8_t *ram=retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM);
    uint8_t *save=retro_get_memory_data(RETRO_MEMORY_SAVE_RAM);
    assert(ram==mapped && retro_get_memory_size(RETRO_MEMORY_SYSTEM_RAM)==16);
    assert(save && retro_get_memory_size(RETRO_MEMORY_SAVE_RAM)==8);
    assert(retro_get_memory_data(199)==NULL && retro_get_memory_size(199)==0);
    save[0]=0x73;
    retro_run();
    assert(videos==1 && polls==1 && audio_frames==2 && frame(ram)==1 && ram[4]==1);
    assert((int16_t)((uint16_t)ram[6] | ((uint16_t)ram[7]<<8))==-2700);
    assert(ram[5]==128 && ram[8]==0 && ram[9]==0 && mask_reads==1 && rumble_calls==1);
    uint8_t state[8]={0};
    assert(retro_serialize_size()==8 && !retro_serialize(NULL,8) && !retro_serialize(state,7));
    assert(retro_serialize(state,8) && !retro_unserialize(state,7));
    selected_speed="fast";
    option_dirty=true;
    retro_cheat_set(2,true,"fixture");
    retro_run(); assert(frame(ram)==2 && ram[8]==1 && ram[9]==1);
    retro_cheat_reset();
    assert(retro_unserialize(state,8) && frame(ram)==1);
    retro_set_controller_port_device(0,RETRO_DEVICE_NONE);
    retro_set_audio_sample_batch(NULL);
    expected_color=0x00200000;
    retro_run(); assert(frame(ram)==2 && ram[4]==0 && ram[6]==0 && ram[7]==0 && individual_audio==2);
    retro_reset(); assert(frame(ram)==0 && save[0]==0x73);
    assert(ram==retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM) && save==retro_get_memory_data(RETRO_MEMORY_SAVE_RAM));
    assert(retro_get_region()==RETRO_REGION_NTSC);
    retro_unload_game(); assert(clear_maps==1 && !mapped && retro_serialize_size()==0);
    assert(retro_get_memory_size(RETRO_MEMORY_SAVE_RAM)==0 && retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM)==NULL);
    struct retro_game_info valid={0};
    valid.data="RKABI";valid.size=5;
    assert(!disk.get_num_images() && !disk.get_image_path(0,name,sizeof name));
    struct retro_game_info slots[2]={valid,{0}};
    assert(!retro_load_game_special(23,NULL,2));
    assert(!retro_load_game_special(23,slots,1));
    valid.path=NULL;
    slots[1]=valid;
    assert(!retro_load_game_special(23,slots,2)); /* Expansion requires a path. */
    memset(&slots[1],0,sizeof slots[1]);
    assert(!retro_load_game_special(22,slots,2));
    assert(retro_load_game_special(23,slots,2) && maps==2);
    assert(retro_get_memory_size(0x100)==8);
    retro_unload_game(); assert(clear_maps==2 && achievement_off==4);
    struct retro_game_info hardware={0};
    hardware.data="RKHWC";hardware.size=5;
    assert(retro_load_game(&hardware));
    const uint8_t variable_state[12]={'R','K','S','T'};
    assert(retro_unserialize(variable_state,sizeof variable_state));
    retro_run();
    retro_run();
    assert(hardware_frames==1 && duplicate_frames==1);
    retro_deinit(); assert(clear_maps==3 && achievement_off==6);
    puts("PASS: Play! libretro.h loads the Rust DLL; media, options, AV, input, rumble, memory, cheats and states round-trip.");
    return 0;
}
