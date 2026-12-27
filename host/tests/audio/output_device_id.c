/* The Output device's id as the settings file keeps it (host/audio_output_devices.h): copied whole or not at all, a line
   too long or with a control character taken as none; and LsVkHost's callbacks appended in order, none shifted. */
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include <stddef.h>
#include "host/audio_output_devices.h"
#include "gpu/vk/vk_api.h"
_Static_assert(offsetof(LsVkHost, options_path) == offsetof(LsVkHost, take_text) + sizeof(((LsVkHost *)0)->take_text),
               "keep the version-23 settings path after text input");
_Static_assert(offsetof(LsVkHost, perf_info) == offsetof(LsVkHost, options_path) + sizeof(((LsVkHost *)0)->options_path),
               "performance info follows the settings path: the devices are the game's, none on LsVkHost");
_Static_assert(offsetof(LsVkHost, main_thread_times) == offsetof(LsVkHost, perf_info) + sizeof(((LsVkHost *)0)->perf_info),
               "append the main thread's times after performance info without shifting earlier callbacks");
_Static_assert(offsetof(LsVkHost, out_of_memory) == offsetof(LsVkHost, main_thread_times) + sizeof(((LsVkHost *)0)->main_thread_times),
               "append the renderer's out-of-memory stop after the main thread's times without shifting earlier callbacks");
_Static_assert(offsetof(LsVkHost, perf_tracking) == offsetof(LsVkHost, out_of_memory) + sizeof(((LsVkHost *)0)->out_of_memory),
               "the performance tracking follows the out-of-memory callback");
int main(void) {
    char id[HOS_OUTPUT_ID_CAP] = "old";
    assert(audio_output_copy_id(id, sizeof id, "opaque=id") && !strcmp(id, "opaque=id"));
    assert(!audio_output_copy_id(id, sizeof id, "bad\nsetting=1") && !strcmp(id, "opaque=id"));
    char big[HOS_OUTPUT_ID_CAP+1]; memset(big, 'x', sizeof big-1); big[sizeof big-1]=0;
    assert(!audio_output_copy_id(id, sizeof id, big));
    FILE *f=tmpfile(); assert(f);
    fputs("audio_output=2\nmicrophone=1\naudio_output_device_id=opaque=id\r\n",f);
    rewind(f); audio_output_read_id(f,id,sizeof id); fclose(f); assert(!strcmp(id,"opaque=id"));
    f=tmpfile(); assert(f); fputs("audio_output_device_id=",f);
    for(int i=0;i<9000;i++) fputc('x',f);
    fputs("\nmicrophone=1\n",f); rewind(f); audio_output_read_id(f,id,sizeof id); fclose(f); assert(!*id);
    f=tmpfile(); assert(f); fputs("audio_output_device_id=bad\tvalue\n",f);
    rewind(f); audio_output_read_id(f,id,sizeof id); fclose(f); assert(!*id);
    return 0;
}
