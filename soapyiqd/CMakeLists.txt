# soapyiqd — SoapySDR module: MT7927/MT6639 IQ daemon (UDP) client.
# Build:
#   cmake -B build -DCMAKE_PREFIX_PATH=$(brew --prefix soapysdr)
#   cmake --build build
# Dev test without install:
#   SOAPY_SDR_PLUGIN_PATH=$PWD/build SoapySDRUtil --find
cmake_minimum_required(VERSION 3.15)
project(soapyiqd VERSION 0.1 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

find_package(SoapySDR REQUIRED)

SOAPY_SDR_MODULE_UTIL(
    TARGET soapyiqd
    SOURCES SoapyIQD.cpp
    VERSION ${PROJECT_VERSION}
)