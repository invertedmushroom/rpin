cmake_minimum_required(VERSION 3.16)
project(RootpinDialog LANGUAGES CXX)

find_package(Qt6 6.2 REQUIRED COMPONENTS Widgets)

add_executable(rpin-dialog track_folder.cpp)
target_compile_features(rpin-dialog PRIVATE cxx_std_17)
target_link_libraries(rpin-dialog PRIVATE Qt6::Widgets)

include(GNUInstallDirs)
install(TARGETS rpin-dialog RUNTIME DESTINATION "${CMAKE_INSTALL_BINDIR}")
