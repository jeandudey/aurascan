#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Jean-Pierre De Jesus DIAZ
#
# SPDX-License-Identifier: MIT

set -ex

cmake $CMAKE_ARGS \
  -GNinja \
  -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX=$PREFIX \
  -DCMAKE_PREFIX_PATH=$PREFIX \
  -DROCM_PATH=$PREFIX \
  -DCMAKE_CXX_COMPILER=$HIPCXX \
  -DGPU_TARGETS="${CONDA_FORGE_DEFAULT_ROCM_GPU_TARGETS}" \
  -DLIBVA_INCLUDE_DIR=$PREFIX/include \
  -DLIBDRM_AMDGPU_INCLUDE_DIR=$PREFIX/include \
  -DCMAKE_EXPORT_COMPILE_COMMANDS=ON \
  -B $SRC_DIR/../build \
  -S .

cmake --build $SRC_DIR/../build --target install
