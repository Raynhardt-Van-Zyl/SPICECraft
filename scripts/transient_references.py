"""References for the decks in `decks/transient`. None of them comes from SPICECraft.

Most circuits have a closed form. Decks E, F, L and R do not, so `integrate` solves their
equations with fixed small steps. The unit tests compare them with steps of double size.

REFERENCES gives for each deck a function of time and the times at which to compare. The
deck files name the voltage. Leakage through reverse junctions and GMIN is left out. It moves
deck M by 5 uV and the others by less.

`deck_check.py --ngspice` also compares each reference with ngspice 44.2 at a very small
largest step.
"""

import bisect
import math
from math import cos, exp, log, pi, sin, sqrt

# Boltzmann constant times 27 degrees Celsius, divided by the elementary charge.
THERMAL = 1.380649e-23 * 300.15 / 1.602176634e-19


def grid(stop, count, corners=(), more=()):
    """Return equal steps up to `stop`, with 200 small steps after each corner.

    The first small step is 5e-8 of the run, and each one is 5 % longer than the one before.
    `more` holds further times."""
    times = {stop * i / count for i in range(count + 1)}
    times.update(more)
    for corner in corners:
        times.add(corner)
        times.update(corner + stop * 1e-6 * (1.05 ** i - 1) for i in range(1, 201))
    return sorted(time for time in times if time <= stop)


def lines(points):
    """Return the straight lines through points (time, value)."""
    times, values = zip(*points)

    def value(time):
        i = min(max(bisect.bisect_right(times, time), 1), len(times) - 1)
        part = (time - times[i - 1]) / (times[i] - times[i - 1])
        return values[i - 1] + (values[i] - values[i - 1]) * min(max(part, 0), 1)

    return value


def pulses(low, high, rise, width, period, count, start=0.0):
    """Return the corners of a PULSE source with equal edges."""
    points = [(0.0, low)] if start else []
    for n in range(count):
        for delay, level in ((0, low), (rise, high), (rise + width, high),
                             (2 * rise + width, low)):
            points.append((start + n * period + delay, level))
    return points


def after_corners(corners, start, solve):
    """Join the solutions of the parts between corners.

    `solve(i, state)` returns the value and the state as functions of the time since corner i."""
    parts, state = [], start
    for i, time in enumerate(corners):
        value, states = solve(i, state)
        parts.append(value)
        if i + 1 < len(corners):
            state = states(corners[i + 1] - time)

    def result(time):
        i = max(bisect.bisect_right(corners, time) - 1, 0)
        return parts[i](time - corners[i])

    return result


def slope(points, i):
    """Return the slope after point i. The source is constant after the last point."""
    if i + 1 == len(points):
        return 0.0
    (t1, v1), (t2, v2) = points[i:i + 2]
    return (v2 - v1) / (t2 - t1)


def rc(points, tau):
    """Return the voltage of an RC filter whose source follows straight lines.

    The voltage follows a ramp late by tau. The rest decays."""
    def solve(i, start):
        rate = slope(points, i)
        late = points[i][1] - rate * tau

        def value(time):
            return late + rate * time + (start - late) * exp(-time / tau)
        return value, value

    return after_corners([time for time, _ in points], points[0][1], solve)


def rlc(points, r, l, c, load=None):
    """Return the capacitor voltage of a series RLC circuit driven by straight lines.

    `load` is a current step out of the capacitor: its time, its rise time and its size. On
    each part the solution is a line plus a free ringing. The start is at rest."""
    decay = r / (2 * l)
    ringing = sqrt(1 / (l * c) - decay ** 2)
    source, current = lines(points), lambda time: 0.0
    corners = [time for time, _ in points]
    if load:
        time, rise, size = load
        current = lines([(0, 0), (time, 0), (time + rise, size)])
        corners = sorted([*corners, time, time + rise])

    def solve(i, state):
        begin = corners[i]
        end = corners[i + 1] if i + 1 < len(corners) else 2 * begin + 1
        u, j = source(begin), current(begin)
        u_rate, j_rate = (source(end) - u) / (end - begin), (current(end) - j) / (end - begin)
        rate = u_rate - r * j_rate
        level = u - r * j - r * c * rate - l * j_rate
        volts = state[0] - level
        # The current of the coil less the current of the line, as a rate of the voltage.
        rise = (state[1] - j) / c - rate
        side = (rise + decay * volts) / ringing

        def value(time):
            angle = ringing * time
            return level + rate * time + exp(-decay * time) * (
                volts * cos(angle) + side * sin(angle))

        def states(time):
            angle = ringing * time
            free = exp(-decay * time) * (
                (side * ringing - decay * volts) * cos(angle)
                - (volts * ringing + decay * side) * sin(angle))
            return value(time), j + j_rate * time + c * (rate + free)
        return value, states

    return after_corners(corners, (points[0][1], 0.0), solve)


def tank(volts, r, l, c):
    """Return the voltage of R, L and C in parallel. The coil starts without current."""
    decay = 1 / (2 * r * c)
    ringing = sqrt(1 / (l * c) - decay ** 2)
    return lambda time: volts * exp(-decay * time) * (
        cos(ringing * time) - decay / ringing * sin(ringing * time))


def filtered_sine(size, frequency, tau):
    """Return the voltage of an RC filter that starts at rest with the sine."""
    angle = 2 * pi * frequency * tau
    return lambda time: size / (1 + angle ** 2) * (
        sin(angle * time / tau) - angle * cos(angle * time / tau) + angle * exp(-time / tau))


def inverter(gate):
    """Return the output of the MOS inverter of decks I and J, with 1 kohm at 5 V.

    The drain current is 5 mA/V2 (Vgs - 1)2 in saturation."""
    over = gate - 1
    if over <= 0:
        return 5.0
    if (output := 5 - 5 * over ** 2) >= over:
        return output
    # Below saturation: 5 - V = 10 (over V - V2 / 2).
    middle = 0.1 + over
    return middle - sqrt(middle ** 2 - 1)


def pwm(time):
    """Return the output of deck K. The switch closes when the sine is above the triangle."""
    phase = time % 50e-6
    triangle = lines(pulses(-1, 1, 24e-6, 1e-6, 50e-6, 1))(phase)
    return 5 / 1001 if 0.8 * sin(2e3 * pi * time) > triangle else 5e9 / (1e9 + 1e3)


def integrate(rates, start, corners, count):
    """Solve x' = rates(time, x) and return the times and the states.

    Each part between two corners has `count` steps. They grow evenly from a small first step
    to a last step that is 100 times larger, because a corner starts fast changes. The method is the
    implicit Runge-Kutta method of Alexander (1977) with three stages and third order. It
    damps fast parts, which a converter without inductor current needs. The rates may
    jump at a corner, so each stage keeps inside its part."""
    g = 0.4358665215084590
    stages = (((), g),
              (((1 - g) / 2,), (1 + g) / 2),
              ((-1.5 * g * g + 4 * g - 0.25, 1.5 * g * g - 5 * g + 1.25), 1.0))
    size = range(len(start))
    times, states = [corners[0]], [list(start)]
    for begin, end in zip(corners, corners[1:]):
        steps = [begin + (end - begin) * (100 ** (i / count) - 1) / 99 for i in range(count)]
        inside = begin + (end - begin) * 1e-9, end - (end - begin) * 1e-9
        for here, there in zip(steps, [*steps[1:], end]):
            h = there - here
            state, slopes = states[-1], []
            guess = list(state)
            for weights, part in stages:
                time = min(max(here + part * h, inside[0]), inside[1])
                known = [state[n] + h * sum(w * s[n] for w, s in zip(weights, slopes))
                         for n in size]
                guess = solve_stage(rates, time, guess, known, h * g)
                slopes.append([(guess[n] - known[n]) / (h * g) for n in size])
            times.append(there)
            states.append(guess)
    return times, states


def solve_stage(rates, time, x, known, h):
    """Solve x = known + h rates(time, x) for one or two unknowns with Newton's method."""
    for _ in range(50):
        now = rates(time, x)
        wrong = [a - b - h * f for a, b, f in zip(x, known, now)]
        columns = []
        for n in range(len(x)):
            shift = 1e-7 * max(abs(x[n]), 1e-6)
            moved = rates(time, [a + shift * (k == n) for k, a in enumerate(x)])
            columns.append([(k == n) - h * (b - a) / shift
                            for k, (a, b) in enumerate(zip(now, moved))])
        if len(x) == 1:
            change = [wrong[0] / columns[0][0]]
        else:
            (a, c), (b, d) = columns
            whole = a * d - b * c
            change = [(d * wrong[0] - b * wrong[1]) / whole, (a * wrong[1] - c * wrong[0]) / whole]
        x = [a - b for a, b in zip(x, change)]
        if all(abs(b) <= 1e-9 * abs(a) + 1e-12 for a, b in zip(x, change)):
            return x
    raise RuntimeError(f"the reference finds no solution at {time} s")


def loaded_inverter(count=300):
    """Deck E: the inverter of 1 kohm at 5 V charges 100 pF. The error is below 0.4 mV."""
    points = pulses(0, 5, 10e-9, 490e-9, 1e-6, 10) + [(10e-6, 0)]
    gate = lines(points)

    def rates(time, state):
        volts, over = state[0], gate(time) - 1
        drain = 0.0
        if over > 0:
            low = min(volts, over)
            drain = 10e-3 * (over * low - low * low / 2)
        return [((5 - volts) / 1e3 - drain) / 100e-12]

    corners = set(time for time, _ in points)
    # The transistor starts to conduct at 1 V, 2 ns after the start of an edge.
    corners |= {n * 1e-6 + delay for n in range(10) for delay in (2e-9, 508e-9)}
    return integrate(rates, [5.0], sorted(corners), count)


def diode_recovery(count=1000):
    """Deck L: 1 kohm turns off a diode with a transit time of 1 us and 2 pF.

    The unknown is the charge of the diode in pC. The voltage would change too suddenly.
    The error is below 1 mV."""
    source = lines([(0, 5), (1e-6, 5), (1.01e-6, -20), (20e-6, -20)])

    def current(volts):
        return 1e-9 * (exp(volts / THERMAL) - 1)

    def charge(volts):
        # The voltage stays below 0.5 V, where the junction would follow another formula.
        return 1e6 * current(volts) + 4 * (1 - sqrt(1 - volts))

    def voltage(target):
        # The curve bends upwards. Newton's method cannot miss from above.
        volts = THERMAL * log(1 + max(target, 0) / 1e-3)
        for _ in range(50):
            rate = 1e6 * (current(volts) + 1e-9) / THERMAL + 2 / sqrt(1 - volts)
            change = (charge(volts) - target) / rate
            volts -= change
            if abs(change) < 1e-12:
                break
        return volts

    def rates(time, state):
        volts = voltage(state[0])
        return [1e12 * ((source(time) - volts) / 1e3 - current(volts))]

    low, high = 0.0, 0.5
    for _ in range(60):
        middle = (low + high) / 2
        low, high = (middle, high) if (5 - middle) / 1e3 > current(middle) else (low, middle)
    # The diode suddenly begins to block after 1.2084 us.
    corners = [0, 1e-6, 1.01e-6, 1.2e-6, 1.2084e-6, 1.24e-6, 20e-6]
    times, states = integrate(rates, [charge(low)], corners, count)
    return times, [[voltage(state[0])] for state in states]


def diode_volts(supply, switch, coil):
    """Return the voltage of the diode with 50 mohm in decks F and R.

    The diode takes the part i of the coil current that the switch does not carry:
    coil = i + (supply + V(i)) / switch with V(i) = 0.05 i + VT log(1 + i / IS). With w = k (1 +
    i / IS) this has the form w + log w = z."""
    scale = THERMAL / switch
    k = 1e-9 * (1 + 0.05 / switch) / scale
    z = (coil - supply / switch) / scale + k + log(k)
    if z < -30:
        logarithm = z - exp(z)
    else:
        w = z - log(z) if z > 2 else 1.0 if z > -1 else exp(z)
        for _ in range(50):
            change = w * (z - w - log(w)) / (1 + w)
            w += change
            if abs(change) <= 1e-14 * w:
                break
        logarithm = log(w)
    return 0.05e-9 * (exp(logarithm - log(k)) - 1) + THERMAL * (logarithm - log(k))


def converter(boost, load, stop, count=60):
    """Decks F and R: 12 V, 100 uH and 10 uF, switched at 100 kHz.

    The gate passes 2.5 V in the middle of its edges of 10 ns. The error is below 0.3 mV in
    deck F and 0.7 mV in deck R."""
    def rates(time, state):
        coil, output = state
        switch = 0.05 if 5e-9 < time % 10e-6 < 5.015e-6 else 1e6
        if boost:
            node = output + diode_volts(output, switch, coil)
            across, charging = 12 - node, coil - node / switch
        else:
            node = -diode_volts(12, switch, coil)
            across, charging = node - output, coil
        return [across / 100e-6, (charging - output / load) / 10e-6]

    cycles = round(stop / 10e-6)
    corners = {0.0, stop} | {n * 10e-6 + delay for n in range(cycles)
                             for delay in (5e-9, 5.015e-6)}
    start = [0.0, 0.0]
    if not boost:
        # The open switch and the load divide 12 V.
        start = [12 / (1e6 + load), 12 * load / (1e6 + load)]
    times, states = integrate(rates, start, sorted(corners), count)
    return times, [state[1:] for state in states]


def table(solution):
    """Return a function through the points of an integration, and their times."""
    times, states = solution
    return lines([(time, state[0]) for time, state in zip(times, states)]), times


def closed(function, stop, count, corners=(), more=()):
    return function, grid(stop, count, corners, more)


def load_step(volts):
    return closed(rlc([(0, 0), (1e-9, volts)], 10, 1e-3, 1e-6, (5e-3, 1e-9, 1e-3)),
                  7e-3, 70000, [0, 5e-3])


def step_after_pulse():
    points = [(0, 0), (1e-6, 400), (10e-6, 400), (11e-6, 0), (500e-6, 0), (500.1e-6, 10e-3)]
    return closed(rlc(points, 10, 100e-6, 100e-9), 1e-3, 100000)


def fast_ringing():
    """Deck N rings with a period of 4.9 ns and decays with 20 ns, but runs for 100 us."""
    return closed(rlc([(0, 0), (1e-9, 5)], 1, 10e-9, 60e-12), 100e-6, 20000, [0],
                  [i * 25e-12 for i in range(12001)])


def many_pulses():
    """Deck Q bends during each edge of 10 ns, so there are four points in each edge."""
    points = pulses(0, 5, 10e-9, 0.5e-6, 1e-6, 1000)
    return closed(rc(points, 10e-6), 1e-3, 50000,
                  more=[time + i * 2.5e-9 for time, _ in points for i in range(4)])


REFERENCES = {
    "a_step_beside_rail": lambda: closed(
        rlc([(0, 0), (1e-9, 1)], 10, 1e-3, 1e-6), 2e-3, 20000, [0]),
    "b_small_tank": lambda: closed(tank(1e-3, 1e6, 1e-3, 1e-6), 5e-3, 20000),
    "c_sine_filter": lambda: closed(filtered_sine(10, 1e3, 1e-4), 10e-3, 20000),
    "d_pulse_filter": lambda: closed(
        rc(pulses(0, 5, 100e-9, 5e-6, 10e-6, 10), 1e-6), 100e-6, 20000),
    "e_inverter_with_load": lambda: table(loaded_inverter()),
    "f_buck": lambda: table(converter(False, 10, 1.5e-3)),
    "g_load_step_10v": lambda: load_step(10),
    "g_load_step_400v": lambda: load_step(400),
    "h_step_after_pulse": step_after_pulse,
    "i_inverter_ramp": lambda: closed(lambda time: inverter(5e3 * time), 1e-3, 20000),
    "j_inverter_behind_filter": lambda: closed(
        lambda time: inverter(5 - 5 * exp(-time / 200e-6)), 1e-3, 20000),
    "k_pwm_switch": lambda: closed(pwm, 2e-3, 20000),
    "l_diode_recovery": lambda: table(diode_recovery()),
    "m_small_junction": lambda: closed(
        rc(pulses(0, -5, 0.1e-9, 50e-9, 1, 1, 5e-9), 1e-9), 100e-9, 20000),
    "n_fast_ringing": fast_ringing,
    "o_short_discharge": lambda: closed(lambda time: 5 * exp(-time / 10e-6), 1e-3, 20000, [0]),
    "p_long_tank": lambda: closed(tank(1, 100e3, 1e-3, 1e-6), 20e-3, 40000),
    "q_many_pulses": many_pulses,
    "r_boost": lambda: table(converter(True, 50, 1e-3)),
}
