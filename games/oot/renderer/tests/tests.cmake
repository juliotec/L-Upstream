# The grass's shaders, run as C++ (tests/README.md). What the package's Rust does is tested beside it, ../src/tests.rs
ls_test(grass_population SOURCES population.cpp CUTS population_constants population_fns FLAGS -O2)
ls_test(grass_population_reach SOURCES population_reach.cpp
        CUTS population_constants population_push_block population_fns population_limits population_patch population_growth
        FLAGS -Wall -Wextra)
ls_test(grass_population_layouts SOURCES population_layouts.cpp CUTS population_record_loop FLAGS -Wall -Wextra)
ls_test(grass_motion_shape SOURCES motion_shape.cpp CUTS motion_corners WARN)
