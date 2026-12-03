"""Regenerate the 32 × 32 periodic void-and-cluster threshold tile."""
from math import exp
from pathlib import Path
from random import Random

SIDE = 32
COUNT = SIDE * SIDE
SEEDS = COUNT // 8
kernel = [exp(-(min(x, SIDE-x)**2 + min(y, SIDE-y)**2) / 4.5)
          for y in range(SIDE) for x in range(SIDE)]

def update(energy, point, sign):
    x, y = point % SIDE, point // SIDE
    for i in range(COUNT):
        energy[i] += sign * kernel[((i // SIDE-y) % SIDE) * SIDE + (i % SIDE-x) % SIDE]

universe = set(range(COUNT))
seeds = set(Random(203).sample(range(COUNT), SEEDS))
energy = [0.] * COUNT
for point in sorted(seeds):
    update(energy, point, 1)

# Relax the seed distribution, moving the densest point to the largest void.
while True:
    dense = max(sorted(seeds), key=energy.__getitem__)
    seeds.remove(dense)
    update(energy, dense, -1)
    void = min(sorted(universe - seeds), key=energy.__getitem__)
    seeds.add(void)
    update(energy, void, 1)
    if void == dense:
        break

tile = bytearray(COUNT)
low, low_energy = seeds.copy(), energy.copy()
for rank in reversed(range(SEEDS)):
    point = max(sorted(low), key=low_energy.__getitem__)
    tile[point] = rank // 4
    low.remove(point)
    update(low_energy, point, -1)
for rank in range(SEEDS, COUNT):
    point = min(sorted(universe - seeds), key=energy.__getitem__)
    tile[point] = rank // 4
    seeds.add(point)
    update(energy, point, 1)
Path(__file__).with_name("blue-noise.bin").write_bytes(tile)
