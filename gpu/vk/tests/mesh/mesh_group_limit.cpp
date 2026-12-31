// create_device's query of the workgroups a mesh draw may ask for (vk_main.cpp, cut): a device that takes 65,535 was asked for
// 70,195.
#include "check.h"
#include "std_all.h"

struct Device {
    uint32_t max_mesh_groups = UINT32_MAX;
    bool mesh_shader = false;
    void* physical = nullptr;
} dev;

// Vulkan's property structures, as far as the query names them: the driver fills the ones in the chain
enum { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FLOAT_CONTROLS_PROPERTIES = 1, VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DRIVER_PROPERTIES,
       VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_SIZE_CONTROL_PROPERTIES, VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES,
       VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MESH_SHADER_PROPERTIES_EXT, VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2 };
struct Link { int sType = 0; void* pNext = nullptr; };
struct VkPhysicalDeviceFloatControlsProperties { int sType = 0; void* pNext = nullptr; };
struct VkPhysicalDeviceDriverProperties { int sType = 0; void* pNext = nullptr; };
struct VkPhysicalDeviceSubgroupSizeControlProperties { int sType = 0; void* pNext = nullptr; };
struct VkPhysicalDeviceSubgroupProperties { int sType = 0; void* pNext = nullptr; };
struct VkPhysicalDeviceProperties2 { int sType = 0; void* pNext = nullptr; };
struct VkPhysicalDeviceMeshShaderPropertiesEXT {
    int sType = 0;
    void* pNext = nullptr;
    uint32_t maxMeshWorkGroupCount[3] = {};
    uint32_t maxMeshWorkGroupTotalCount = 0;
};
static uint32_t driver_x, driver_total;
static int asked;
void vkGetPhysicalDeviceProperties2(void*, VkPhysicalDeviceProperties2* p) {
    for (Link* l = reinterpret_cast<Link*>(p); l; l = static_cast<Link*>(l->pNext))
        if (l->sType == VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MESH_SHADER_PROPERTIES_EXT) {
            auto* m = reinterpret_cast<VkPhysicalDeviceMeshShaderPropertiesEXT*>(l);
            m->maxMeshWorkGroupCount[0] = driver_x, m->maxMeshWorkGroupTotalCount = driver_total, asked++;
        }
}
static uint32_t queried(bool mesh, uint32_t x, uint32_t total) {   // dev.max_mesh_groups after create_device's query
    dev.max_mesh_groups = UINT32_MAX, dev.mesh_shader = mesh, driver_x = x, driver_total = total, asked = 0;
    {
#include "cut/mesh_group_query.inc"
    }
    return dev.max_mesh_groups;
}

TEST_CASE("the limit is the smaller of the x and the total, and asked only with the extension on") {
    CHECK(queried(true, 65535, 4194304) == 65535);
    CHECK(asked == 1);
    CHECK(queried(true, 4194304, 1000000) == 1000000);
    CHECK((queried(false, 65535, 4194304) == UINT32_MAX && asked == 0));
}
