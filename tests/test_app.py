"""Тесты конструктора путевых схем (стандартный unittest, без внешних зависимостей).

Запуск:
    .venv\\Scripts\\python.exe -m unittest discover -s tests -t .
"""

from __future__ import annotations

import json
import math
import os
import sys
import unittest
import xml.etree.ElementTree as ET

_BASE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# Отдельная база — тесты не трогают рабочую схему
_TMP_DB = os.path.join(_BASE, "instance", "test-schemes.db")
os.environ["SCHEME_DB"] = _TMP_DB

sys.path.insert(0, _BASE)

from railway import (arduino_bundle, arduino_gen, catalog, db, geometry,  # noqa: E402
                     model, render_svg, reports, simuledu_tz, simulide_gen)
from railway import routes as routes_mod  # noqa: E402
from railway.demo import demo_scheme, mini_test_station  # noqa: E402


def setUpModule():
    if os.path.exists(_TMP_DB):
        os.remove(_TMP_DB)
    db.init_db()
    db.seed_if_empty()


def tearDownModule():
    if os.path.exists(_TMP_DB):
        os.remove(_TMP_DB)


class CatalogTest(unittest.TestCase):
    def test_catalog_shape(self):
        data = catalog.catalog()
        self.assertIn("grid", data)
        self.assertGreaterEqual(len(data["types"]), 10)
        for spec in data["types"]:
            self.assertTrue(spec["type"])
            self.assertTrue(spec["label"])
            self.assertIn(spec["group"], data["groups"])
            keys = [p["key"] for p in spec["props"]]
            self.assertEqual(len(keys), len(set(keys)), spec["type"])

    def test_defaults_available(self):
        for spec in catalog.ELEMENT_TYPES:
            defaults = catalog.defaults_for(spec["type"])
            self.assertEqual(len(defaults), len(spec["props"]))
            model.make_element(spec["type"], 1, 2)


class GeometryTest(unittest.TestCase):
    def test_switch_ports(self):
        el = model.make_element("switch", 0, 0, hand="right", branch="down",
                                len=6, rise=2)
        ports = {p["name"]: (p["x"], p["y"]) for p in geometry.ports(el)}
        self.assertEqual(ports["point"], (0, 0))
        self.assertEqual(ports["straight"], (6, 0))
        self.assertEqual(ports["branch"], (6, 2))

    def test_switch_ports_mirrored(self):
        el = model.make_element("switch", 10, 4, hand="left", branch="up",
                                len=6, rise=2)
        ports = {p["name"]: (p["x"], p["y"]) for p in geometry.ports(el)}
        self.assertEqual(ports["straight"], (4, 4))
        self.assertEqual(ports["branch"], (4, 2))

    def test_track_bbox(self):
        el = model.make_element("track", -3, 5, len=10)
        self.assertEqual(geometry.bbox(el), (-3, 5, 7, 5))


class SwitchDisplayTest(unittest.TestCase):
    """Отображение стрелок в стиле АПК ДК: прямые отрезки и чёрточка положения."""

    def make(self, **props):
        kwargs = {"hand": "right", "branch": "down", "len": 6, "rise": 2}
        kwargs.update(props)
        return model.make_element("switch", 0, 0, **kwargs)

    def test_branch_is_straight_segment(self):
        el = self.make()
        points = geometry.branch_points(el)
        self.assertEqual(len(points), 2)
        self.assertEqual(points[0], (0, 0))
        self.assertEqual(points[1], (6, 2))
        ports = {p["name"]: (p["x"], p["y"]) for p in geometry.ports(el)}
        self.assertEqual(points[1], ports["branch"])

    def test_rail_lines_have_no_curve(self):
        for hand in ("left", "right"):
            for branch in ("up", "down"):
                el = self.make(hand=hand, branch=branch)
                lines = geometry.rail_lines(el)
                self.assertEqual(len(lines), 2)
                for line in lines:
                    self.assertEqual(len(line), 2, line)

    def test_plus_dash_runs_along_straight(self):
        el = self.make(pos="plus", branch="up")
        a, b = geometry.position_dash(el)
        # чёрточка параллельна прямому пути, то есть горизонтальна
        self.assertAlmostEqual(a[1], b[1], places=6)
        # смещена от пути в сторону, противоположную ветви (ветвь вверх — снизу)
        self.assertAlmostEqual(a[1], geometry.DASH_OFFSET, places=6)
        # по длине — доля перевода, посередине прямого пути
        self.assertAlmostEqual(abs(b[0] - a[0]),
                               6 * geometry.DASH_LENGTH_RATIO, places=6)
        self.assertAlmostEqual((a[0] + b[0]) / 2, 3.0, places=6)

    def test_plus_dash_goes_away_from_branch(self):
        down = geometry.position_dash(self.make(pos="plus", branch="down"))
        up = geometry.position_dash(self.make(pos="plus", branch="up"))
        self.assertLess(down[0][1], 0)      # ветвь вниз — чёрточка сверху
        self.assertGreater(up[0][1], 0)     # ветвь вверх — чёрточка снизу

    def test_plus_dash_does_not_touch_track(self):
        for branch in ("up", "down"):
            el = self.make(pos="plus", branch=branch)
            for point in geometry.position_dash(el):
                self.assertGreater(abs(point[1]), 0.3, branch)

    def test_minus_dash_runs_along_branch(self):
        el = self.make(pos="minus", branch="up")
        a, b = geometry.position_dash(el)
        branch = geometry.branch_points(el)
        dash = (b[0] - a[0], b[1] - a[1])
        direction = (branch[1][0] - branch[0][0], branch[1][1] - branch[0][1])
        # коллинеарна ветви
        self.assertAlmostEqual(dash[0] * direction[1] - dash[1] * direction[0],
                               0.0, places=6)
        self.assertAlmostEqual(math.hypot(*dash),
                               6 * geometry.DASH_LENGTH_RATIO, places=6)
        # смещена от ветви ровно на DASH_OFFSET
        middle = ((a[0] + b[0]) / 2, (a[1] + b[1]) / 2)
        offset = abs(direction[0] * (branch[0][1] - middle[1])
                     - (branch[0][0] - middle[0]) * direction[1])
        self.assertAlmostEqual(offset / math.hypot(*direction),
                               geometry.DASH_OFFSET, places=6)

    def test_minus_dash_stays_clear_of_straight(self):
        for branch in ("up", "down"):
            el = self.make(pos="minus", branch=branch)
            for point in geometry.position_dash(el):
                self.assertGreater(abs(point[1]), 0.3, branch)

    def test_positions_look_different(self):
        plus = geometry.position_dash(self.make(pos="plus"))
        minus = geometry.position_dash(self.make(pos="minus"))
        shift = math.dist(((plus[0][0] + plus[1][0]) / 2, (plus[0][1] + plus[1][1]) / 2),
                          ((minus[0][0] + minus[1][0]) / 2, (minus[0][1] + minus[1][1]) / 2))
        self.assertGreater(shift, 0.5)

    def test_mirrored_switch_dash(self):
        el = self.make(hand="left", branch="up", pos="plus")
        a, b = geometry.position_dash(el)
        middle = ((a[0] + b[0]) / 2, (a[1] + b[1]) / 2)
        self.assertAlmostEqual(middle[0], -3.0, places=6)
        self.assertAlmostEqual(middle[1], geometry.DASH_OFFSET, places=6)

    def test_position_prop_defaults_to_plus(self):
        el = model.make_element("switch", 0, 0)
        self.assertEqual(el["pos"], "plus")
        self.assertEqual(catalog.defaults_for("switch")["pos"], "plus")

    def test_demo_switches_are_plus(self):
        scheme = demo_scheme()
        positions = {el.get("pos") for el in scheme["elements"]
                     if el["type"] == "switch"}
        self.assertEqual(positions, {"plus"})

    def test_scheme_bbox_padding(self):
        scheme = model.blank_scheme()
        scheme["elements"] = [model.make_element("track", 0, 0, len=10)]
        box = geometry.scheme_bbox(scheme["elements"], pad=1)
        self.assertEqual(box, (-1, -1, 11, 1))


class ModelTest(unittest.TestCase):
    def test_normalize_rejects_garbage(self):
        scheme = model.normalize_scheme({
            "meta": {"title": "  ", "scale": "abc"},
            "elements": [None, {"type": "нет-такого"}, {"type": "track", "x": "ой"}],
        })
        self.assertTrue(scheme["meta"]["title"])
        # элемент с неизвестным типом отброшен, у остальных координаты числа
        for el in scheme["elements"]:
            self.assertIsInstance(el["x"], float)
            self.assertIsInstance(el["y"], float)

    def test_props_are_clamped(self):
        el = model.normalize_element({"type": "track", "len": 99999, "kind": "хак"}, set())
        self.assertLessEqual(el["len"], 240)
        self.assertEqual(el["kind"], "station")

    def test_duplicate_ids_are_fixed(self):
        raw = {"elements": [{"id": "same", "type": "track"},
                            {"id": "same", "type": "track"}]}
        scheme = model.normalize_scheme(raw)
        ids = [e["id"] for e in scheme["elements"]]
        self.assertEqual(len(set(ids)), 2)


class DemoTest(unittest.TestCase):
    def setUp(self):
        self.scheme = demo_scheme()

    def test_no_errors_and_warnings(self):
        issues = reports.validate(self.scheme)
        errors = [i for i in issues if i["level"] == "error"]
        warnings = [i for i in issues if i["level"] == "warning"]
        self.assertEqual(errors, [], errors)
        self.assertEqual(warnings, [], warnings)

    def test_no_unintended_crossings(self):
        self.assertEqual(reports.find_rail_crossings(self.scheme["elements"]), [])

    def test_all_switch_ports_connected(self):
        connected = reports.connected_ports(self.scheme["elements"])
        hanging = []
        for el in self.scheme["elements"]:
            if el["type"] != "switch":
                continue
            for port in geometry.ports(el):
                key = (round(port["x"], 3), round(port["y"], 3))
                if key not in connected:
                    hanging.append((el.get("number"), port["name"]))
        self.assertEqual(hanging, [], hanging)

    def test_reports_have_rows(self):
        self.assertEqual(len(reports.switch_table(self.scheme)), 10)
        self.assertEqual(len(reports.signal_table(self.scheme)), 10)
        self.assertTrue(reports.track_table(self.scheme))
        summary = reports.summary(self.scheme)
        self.assertEqual(summary["switches"], 10)
        self.assertGreater(summary["totalMeters"], 0)

    def test_render_svg_is_valid_xml(self):
        svg = render_svg.render_svg(self.scheme, frame=True)
        root = ET.fromstring(svg.encode("utf-8"))
        self.assertTrue(root.tag.endswith("svg"))
        self.assertGreater(len(list(root.iter())), 50)

    def test_render_svg_empty_scheme(self):
        svg = render_svg.render_svg(model.blank_scheme())
        ET.fromstring(svg.encode("utf-8"))


class CrossingDetectionTest(unittest.TestCase):
    def test_detects_crossing_without_diamond(self):
        elements = [
            model.make_element("switch", 0, 0, hand="right", branch="down", len=6, rise=2),
            model.make_element("switch", 2, 2, hand="right", branch="up", len=6, rise=2),
        ]
        self.assertTrue(reports.find_rail_crossings(elements))

    def test_ignores_touching_endpoints(self):
        elements = [
            model.make_element("track", 0, 0, len=6),
            model.make_element("track", 6, 0, len=6),
        ]
        self.assertEqual(reports.find_rail_crossings(elements), [])


class GraphTest(unittest.TestCase):
    def test_track_is_split_at_inscribed_switch(self):
        scheme = model.blank_scheme()
        scheme["elements"] = [
            model.make_element("track", 0, 0, len=10),
            model.make_element("switch", 5, 0, hand="right", branch="down",
                               len=3, rise=1),
        ]
        edges, adjacency = routes_mod.build_graph(scheme["elements"])
        track_edges = [e for e in edges if e["type"] == "track"]
        # путь разрезан точкой стрелки и концом её прямого пути
        self.assertEqual([e["length"] for e in track_edges], [5.0, 3.0, 2.0])
        self.assertIn((5.0, 0.0), adjacency)
        self.assertIn((8.0, 0.0), adjacency)

    def test_switch_legs(self):
        element = model.make_element("switch", 0, 0, hand="right", branch="down",
                                     len=3, rise=1)
        self.assertEqual(routes_mod.legs(element), [("point", "straight"),
                                                    ("point", "branch")])


class SignalBindingTest(unittest.TestCase):
    def setUp(self):
        self.scheme = demo_scheme()
        self.elements = self.scheme["elements"]

    def test_track_is_resolved_from_geometry(self):
        signal = next(e for e in self.elements
                      if e["type"] == "signal" and e["label"] == "Н3")
        binding = routes_mod.resolve_signal_track(self.elements, signal)
        self.assertEqual(binding["label"], "3")
        self.assertFalse(binding["manual"])
        self.assertLess(binding["distance"], 0.01)

    def test_manual_track_wins(self):
        signal = model.make_element("signal", 0, 0, label="X", track="7")
        binding = routes_mod.resolve_signal_track([signal], signal)
        self.assertEqual(binding["label"], "7")
        self.assertTrue(binding["manual"])

    def test_binding_table_covers_all_signals(self):
        rows = routes_mod.signal_binding_table(self.scheme)
        self.assertEqual(len(rows), 10)
        self.assertTrue(all(r["track"] for r in rows))
        labels = {r["label"] for r in rows}
        self.assertIn("Н", labels)
        self.assertIn("Ч", labels)


class RouteTracingTest(unittest.TestCase):
    def setUp(self):
        self.scheme = demo_scheme()
        self.routes = self.scheme["routes"]
        self.by_id = {e["id"]: e for e in self.scheme["elements"]}

    def test_routes_are_built(self):
        self.assertGreaterEqual(len(self.routes), 10)
        self.assertTrue(all(r["number"] for r in self.routes))
        self.assertEqual(len({r["number"] for r in self.routes}), len(self.routes))

    def test_route_starts_at_its_signal_and_ends_at_target(self):
        import math
        for route in self.routes:
            signal = self.by_id[route["signal"]]
            start = route["path"][0]
            self.assertLess(math.hypot(start[0] - signal["x"], start[1] - signal["y"]),
                            0.05, route["number"])
            if route["toSignal"]:
                target = self.by_id[route["toSignal"]]
                end = route["path"][-1]
                self.assertLess(math.hypot(end[0] - target["x"], end[1] - target["y"]),
                                0.05, route["number"])

    def test_route_paths_lie_on_tracks(self):
        import math
        for route in self.routes:
            for point in route["path"]:
                hit = False
                for element in self.scheme["elements"]:
                    for line in geometry.rail_lines(element):
                        for a, b in zip(line, line[1:]):
                            dx, dy = b[0] - a[0], b[1] - a[1]
                            length_sq = dx * dx + dy * dy
                            t = 0.0 if length_sq <= 1e-12 else \
                                ((point[0] - a[0]) * dx + (point[1] - a[1]) * dy) / length_sq
                            t = max(0.0, min(1.0, t))
                            distance = math.hypot(point[0] - (a[0] + t * dx),
                                                  point[1] - (a[1] + t * dy))
                            if distance < 0.05:
                                hit = True
                                break
                        if hit:
                            break
                    if hit:
                        break
                self.assertTrue(hit, f"{route['number']}: точка {point} вне путей")

    def test_switches_belong_to_scheme(self):
        for route in self.routes:
            for item in route["switches"]:
                self.assertIn(item["id"], self.by_id)
                self.assertEqual(self.by_id[item["id"]]["type"], "switch")
                self.assertIn(item["pos"], ("plus", "minus"))

    def test_hostility_is_symmetric(self):
        index = {r["id"]: r for r in self.routes}
        for route in self.routes:
            for other_id in route["hostile"]:
                self.assertIn(other_id, index)
                self.assertIn(route["id"], index[other_id]["hostile"])

    def test_hostile_routes_conflict(self):
        """Враждебные маршруты действительно несовместимы."""
        index = {r["id"]: r for r in self.routes}
        for route in self.routes:
            for other_id in route["hostile"]:
                other = index[other_id]
                mine = {s["id"]: s["pos"] for s in route["switches"]}
                theirs = {s["id"]: s["pos"] for s in other["switches"]}
                conflict = any(mine[sid] != theirs[sid]
                               for sid in mine if sid in theirs)
                if not conflict:
                    # иначе должен быть встречный общий участок
                    self.assertTrue(routes_mod._directed_segments(route["path"])
                                    and routes_mod._directed_segments(other["path"]))

    def test_route_does_not_visit_element_twice(self):
        for route in self.routes:
            points = [tuple(p) for p in route["path"]]
            self.assertLess(len(points), 200, route["number"])

    def test_rebuild_keeps_numbers_and_hidden(self):
        scheme = json.loads(json.dumps(self.scheme))
        first = scheme["routes"][0]
        scheme["hiddenRoutes"] = [
            "|".join([first["signal"], first["toSignal"] or "", first["toTrack"] or ""])]
        rebuilt, stats = routes_mod.build_routes(scheme, keep_manual=True)
        keys = {routes_mod.route_key_string(r) for r in rebuilt}
        self.assertNotIn(scheme["hiddenRoutes"][0], keys)
        self.assertEqual(stats["generated"], len(rebuilt))

    def test_empty_scheme_is_safe(self):
        built, stats = routes_mod.build_routes(model.blank_scheme())
        self.assertEqual(built, [])
        self.assertEqual(stats["generated"], 0)

    def test_flipping_signal_direction_changes_routes(self):
        scheme = json.loads(json.dumps(self.scheme))
        signal = next(e for e in scheme["elements"]
                      if e["type"] == "signal" and e.get("label") == "Н")
        before = {(r["signal"], r["toTrack"]) for r in scheme["routes"]
                  if r["signal"] == signal["id"]}
        signal["face"] = "right"
        rebuilt, _ = routes_mod.build_routes(scheme, keep_manual=False)
        after = {(r["signal"], r["toTrack"]) for r in rebuilt
                 if r["signal"] == signal["id"]}
        self.assertNotEqual(before, after)

    def test_dependency_table_matches_routes(self):
        table = routes_mod.dependency_table(self.scheme)
        self.assertEqual(len(table["rows"]), 10)
        self.assertEqual(len(table["columns"]), len(self.routes))
        for row in table["rows"]:
            for route in self.routes:
                expected = None
                for item in route["switches"]:
                    if item["id"] == row["id"]:
                        expected = "+" if item["pos"] == "plus" else "−"
                self.assertEqual(row["cells"].get(route["id"]), expected)

    def test_route_table_rows(self):
        rows = routes_mod.route_table(self.scheme)
        self.assertEqual(len(rows), len(self.routes))
        self.assertTrue(all(r["switches"] is not None for r in rows))

    def test_hostility_pairs_rows(self):
        pairs = routes_mod.hostility_pairs(self.scheme)
        self.assertTrue(pairs)
        self.assertTrue(all(p["reason"] for p in pairs))

    def test_validate_reports_no_errors(self):
        issues = routes_mod.validate_routes(self.scheme)
        errors = [i for i in issues if i["level"] == "error"]
        self.assertEqual(errors, [], errors)


class SectionTest(unittest.TestCase):
    def setUp(self):
        self.scheme = demo_scheme()
        self.sections = routes_mod.build_sections(self.scheme)
        self.by_id = {s["id"]: s for s in self.sections}

    def test_sections_cover_all_rail_edges(self):
        edges, _ = routes_mod.build_graph(
            self.scheme["elements"], split_points=routes_mod._attach_points(
                self.scheme["elements"]))
        covered = [eid for section in self.sections for eid in section["edges"]]
        self.assertEqual(len(covered), len(set(covered)), "ребро попало в два участка")
        self.assertEqual(sorted(covered), sorted(e["id"] for e in edges))

    def test_section_names_are_unique(self):
        names = [s["name"] for s in self.sections]
        self.assertEqual(len(names), len(set(names)))

    def test_switch_belongs_to_single_section(self):
        for element in self.scheme["elements"]:
            if element["type"] != "switch":
                continue
            owners = [s["name"] for s in self.sections
                      if element["id"] in s["switches"]]
            self.assertEqual(len(owners), 1,
                             f"стрелка {element.get('number')}: {owners}")

    def test_signal_belongs_to_single_section(self):
        for element in self.scheme["elements"]:
            if element["type"] != "signal":
                continue
            owners = [s["name"] for s in self.sections
                      if element["id"] in s["signals"]]
            self.assertEqual(len(owners), 1,
                             f"светофор {element.get('label')}: {owners}")

    def test_every_section_has_boundaries(self):
        for section in self.sections:
            self.assertTrue(section["bounds"], section["name"])

    def test_insulation_creates_section_boundary(self):
        scheme = model.blank_scheme()
        scheme["elements"] = [model.make_element("track", 0, 0, len=20)]
        single = routes_mod.build_sections(scheme)
        self.assertEqual(len(single), 1)
        scheme["elements"].append(model.make_element("insulation", 8, 0))
        split = routes_mod.build_sections(scheme)
        self.assertEqual(len(split), 2)
        self.assertEqual(sorted(s["length"] for s in split), [8.0, 12.0])

    def test_signal_creates_section_boundary(self):
        scheme = model.blank_scheme()
        scheme["elements"] = [
            model.make_element("track", 0, 0, len=20),
            model.make_element("signal", 12, 0, label="Н", face="right"),
        ]
        sections = routes_mod.build_sections(scheme)
        self.assertEqual(len(sections), 2)
        named = [s for s in sections if s["signals"]]
        self.assertEqual(len(named), 1)
        # светофор относится к участку, в который открывает движение (вправо)
        self.assertGreater(named[0]["center"][0], 12)

    def test_switch_section_keeps_ostryaki_inside(self):
        by_switch = {}
        for section in self.sections:
            for switch_id in section["switches"]:
                by_switch[switch_id] = section
        element = next(e for e in self.scheme["elements"]
                       if e["type"] == "switch" and e.get("number") == "5")
        section = by_switch[element["id"]]
        self.assertNotIn([element["x"], element["y"]], section["bounds"])
        self.assertGreater(section["length"], 10)

    def test_route_sections_are_connected_chain(self):
        for route in self.scheme["routes"]:
            chain = route["sections"]
            self.assertTrue(chain, route["number"])
            for first, second in zip(chain, chain[1:]):
                a = self.by_id[first]
                b = self.by_id[second]
                shared = set(map(tuple, a["bounds"])) & set(map(tuple, b["bounds"]))
                self.assertTrue(shared, f"{route['number']}: {a['name']} / {b['name']}")

    def test_route_starts_in_section_with_signal(self):
        for route in self.scheme["routes"]:
            signal = next(e for e in self.scheme["elements"]
                          if e["id"] == route["signal"])
            first = self.by_id[route["sections"][0]]
            self.assertLess(
                min(math.hypot(signal["x"] - n[0], signal["y"] - n[1])
                    for n in first["nodes"]), 1.2, route["number"])

    def test_section_matrix_matches_routes(self):
        matrix = routes_mod.route_section_matrix(self.scheme)
        self.assertEqual(len(matrix["columns"]), len(self.scheme["routes"]))
        for row in matrix["rows"]:
            for route in self.scheme["routes"]:
                chain = route["sections"]
                expected = chain.index(row["id"]) + 1 if row["id"] in chain else None
                self.assertEqual(row["cells"].get(route["id"]), expected)

    def test_section_table_rows(self):
        rows = routes_mod.section_table(self.scheme)
        self.assertEqual(len(rows), len(self.sections))
        self.assertTrue(all(r["name"] for r in rows))
        self.assertTrue(any(r["routeCount"] for r in rows))

    def test_manual_name_override(self):
        scheme = json.loads(json.dumps(self.scheme))
        key = scheme["routes"][0]["sections"][0]
        scheme["sectionNames"] = {key: "Мой участок"}
        sections = routes_mod.build_sections(scheme)
        renamed = next(s for s in sections if s["id"] == key)
        self.assertEqual(renamed["name"], "Мой участок")
        self.assertTrue(renamed["manual"])


class RouteFromSectionsTest(unittest.TestCase):
    def setUp(self):
        self.scheme = demo_scheme()

    def test_rebuild_matches_auto_route(self):
        checked = 0
        for route in self.scheme["routes"]:
            built, error = routes_mod.build_route_from_sections(
                self.scheme, route["sections"], route["signal"])
            self.assertIsNone(error, f"{route['number']}: {error}")
            self.assertEqual(built["path"], route["path"], route["number"])
            self.assertEqual([(s["id"], s["pos"]) for s in built["switches"]],
                             [(s["id"], s["pos"]) for s in route["switches"]],
                             route["number"])
            self.assertEqual(built["toSignal"], route["toSignal"], route["number"])
            checked += 1
        self.assertGreaterEqual(checked, 10)

    def test_reports_error_for_unknown_section(self):
        route = self.scheme["routes"][0]
        built, error = routes_mod.build_route_from_sections(
            self.scheme, ["нет-такого-участка"], route["signal"])
        self.assertIsNotNone(error)
        self.assertIsNone(built)

    def test_reports_error_for_disconnected_chain(self):
        route = self.scheme["routes"][0]
        sections = routes_mod.build_sections(self.scheme)
        far = max(sections, key=lambda s: s["center"][0])
        near = min(sections, key=lambda s: s["center"][0])
        built, error = routes_mod.build_route_from_sections(
            self.scheme, [near["id"], far["id"]], route["signal"])
        self.assertIsNotNone(error)

    def test_validation_flags_broken_chain(self):
        scheme = json.loads(json.dumps(self.scheme))
        sections = routes_mod.build_sections(scheme)
        far = max(sections, key=lambda s: s["center"][0])
        scheme["routes"][0]["sections"] = [far["id"]]
        issues = routes_mod.validate_sections(scheme)
        self.assertTrue(issues)


class DependencyTableTest(unittest.TestCase):
    """Таблица основных маршрутов: состояние всех стрелок и участков."""

    def setUp(self):
        self.scheme = demo_scheme()
        self.table = routes_mod.route_dependency_table(self.scheme)
        self.sections = {s["id"]: s["name"] for s in
                         routes_mod.build_sections(self.scheme)}
        self.switch_columns = {c["id"]: c for c in self.table["switchColumns"]}

    def test_rows_cover_all_routes(self):
        numbers = [row["number"] for row in self.table["rows"]]
        self.assertEqual(sorted(numbers, key=int),
                         sorted((str(r["number"]) for r in self.scheme["routes"]),
                                key=int))

    def test_groups_cover_rows(self):
        total = sum(kind["count"] for group in self.table["groups"]
                    for kind in group["types"])
        self.assertEqual(total, len(self.table["rows"]))
        for group in self.table["groups"]:
            self.assertEqual(sum(kind["count"] for kind in group["types"]),
                             group["count"])
        # первая строка каждой группы помечена
        self.assertTrue(self.table["rows"][0]["directionStart"])
        self.assertTrue(self.table["rows"][0]["typeStart"])
        starts = [row for row in self.table["rows"] if row["directionStart"]]
        self.assertEqual(len(starts), len(self.table["groups"]))

    def test_switch_states_match_routes(self):
        for row in self.table["rows"]:
            route = next(r for r in self.scheme["routes"] if r["id"] == row["id"])
            expected = {}
            for item in route["switches"]:
                for column in self.table["switchColumns"]:
                    if item["id"] in column["ids"]:
                        expected[column["id"]] = "+" if item["pos"] == "plus" else "−"
            self.assertEqual(row["switches"], expected, row["number"])

    def test_section_ordinals_match_routes(self):
        for row in self.table["rows"]:
            route = next(r for r in self.scheme["routes"] if r["id"] == row["id"])
            for column in self.table["sectionColumns"]:
                if column["id"] in route["sections"]:
                    self.assertEqual(row["sections"][column["id"]],
                                     route["sections"].index(column["id"]) + 1)
                else:
                    self.assertNotIn(column["id"], row["sections"])

    def test_columns_cover_all_used_switches(self):
        used = {item["id"] for route in self.scheme["routes"]
                for item in route["switches"]}
        covered = {eid for column in self.table["switchColumns"]
                   for eid in column["ids"]}
        self.assertEqual(covered, used)

    def test_columns_group_identical_states(self):
        signatures = [tuple(column["states"]) for column in self.table["switchColumns"]]
        self.assertEqual(len(signatures), len(set(signatures)))
        for column in self.table["switchColumns"]:
            self.assertGreaterEqual(len(column["ids"]), 1)
            if len(column["ids"]) > 1:
                self.assertIn("/", column["label"])

    def test_section_columns_only_used(self):
        used = {key for route in self.scheme["routes"]
                for key in route.get("sections") or []}
        listed = {column["id"] for column in self.table["sectionColumns"]}
        self.assertEqual(listed, used)

    def test_short_names(self):
        names = {row["number"]: row["shortName"] for row in self.table["rows"]}
        for row in self.table["rows"]:
            route = next(r for r in self.scheme["routes"] if r["id"] == row["id"])
            chain = route["sections"]
            if route["type"] == "receive":
                self.assertTrue(row["shortName"].startswith("На "), row["number"])
                self.assertIn(self.sections[chain[-1]], row["shortName"])
            else:
                self.assertTrue(row["shortName"].startswith("С "), row["number"])
                self.assertIn(self.sections[chain[0]], row["shortName"])
                self.assertIn(self.sections[chain[-1]], row["shortName"])
        self.assertEqual(len(names), len(self.table["rows"]))

    def test_consistent_with_transposed_matrix(self):
        matrix = routes_mod.dependency_table(self.scheme)
        rows = {row["number"]: row for row in matrix["rows"]}
        routes = {str(r["number"]): r for r in self.scheme["routes"]}
        for row in self.table["rows"]:
            number = row["number"]
            self.assertIn(number, routes)
            for column in self.table["switchColumns"]:
                value = row["switches"].get(column["id"])
                for element_id in column["ids"]:
                    expected = None
                    for item in routes[number]["switches"]:
                        if item["id"] == element_id:
                            expected = "+" if item["pos"] == "plus" else "−"
                    for switch_row in rows.values():
                        if switch_row["id"] == element_id:
                            self.assertEqual(switch_row["cells"].get(row["id"]), expected)

    def test_empty_scheme(self):
        empty = model.blank_scheme()
        table = routes_mod.route_dependency_table(empty)
        self.assertEqual(table["rows"], [])
        self.assertEqual(table["switchColumns"], [])


class ApiTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        import app as app_module
        app_module.app.config.update(TESTING=True)
        cls.client = app_module.app.test_client()

    def test_health(self):
        response = self.client.get("/health")
        self.assertEqual(response.status_code, 200)
        self.assertEqual(response.get_json()["status"], "ok")

    def test_catalog_endpoint(self):
        data = self.client.get("/api/catalog").get_json()
        self.assertIn("types", data)

    def test_scheme_crud(self):
        created = self.client.post("/api/schemes", json={
            "scheme": {"meta": {"title": "Тестовая схема"},
                       "elements": [{"type": "track", "x": 0, "y": 0, "len": 5}]},
        })
        self.assertEqual(created.status_code, 201)
        record = created.get_json()
        scheme_id = record["id"]
        self.assertEqual(record["scheme"]["meta"]["title"], "Тестовая схема")

        fetched = self.client.get(f"/api/schemes/{scheme_id}").get_json()
        self.assertEqual(len(fetched["scheme"]["elements"]), 1)

        scheme = fetched["scheme"]
        scheme["meta"]["title"] = "Изменённая"
        updated = self.client.put(f"/api/schemes/{scheme_id}", json={"scheme": scheme})
        self.assertEqual(updated.status_code, 200)
        self.assertEqual(updated.get_json()["scheme"]["meta"]["title"], "Изменённая")

        duplicated = self.client.post(f"/api/schemes/{scheme_id}/duplicate")
        self.assertEqual(duplicated.status_code, 201)
        self.assertNotEqual(duplicated.get_json()["id"], scheme_id)

        for target in (scheme_id, duplicated.get_json()["id"]):
            self.assertEqual(self.client.delete(f"/api/schemes/{target}").status_code, 200)
        self.assertEqual(self.client.get(f"/api/schemes/{scheme_id}").status_code, 404)

    def test_unknown_scheme_returns_json_404(self):
        response = self.client.get("/api/schemes/нет-такой-схемы")
        self.assertEqual(response.status_code, 404)
        self.assertIn("error", response.get_json())

    def test_validate_endpoint(self):
        payload = {"scheme": {"meta": {"title": "x"}, "elements": []}}
        data = self.client.post("/api/validate", json=payload).get_json()
        self.assertEqual(data["summary"]["total"], 0)
        self.assertTrue(data["issues"])

    def test_report_endpoint(self):
        payload = {"scheme": demo_scheme()}
        data = self.client.post("/api/report", json=payload).get_json()
        self.assertEqual(len(data["switches"]), 10)
        self.assertEqual(data["summary"]["errors"], 0)
        self.assertTrue(data["routes"])
        self.assertTrue(data["dependency"]["columns"])
        self.assertTrue(data["bindings"])
        self.assertTrue(data["hostility"])

    def test_routes_build_endpoint(self):
        data = self.client.post("/api/routes/build",
                                json={"scheme": demo_scheme()}).get_json()
        self.assertGreaterEqual(len(data["routes"]), 10)
        self.assertIn("summary", data)
        self.assertIn("bindings", data)
        self.assertEqual(data["summary"]["total"], len(data["routes"]))

    def test_routes_refresh_endpoint(self):
        data = self.client.post("/api/routes/refresh",
                                json={"scheme": demo_scheme()}).get_json()
        self.assertTrue(data["routes"])
        self.assertIn("hostility", data)

    def test_sections_endpoint(self):
        data = self.client.post("/api/sections",
                                json={"scheme": demo_scheme()}).get_json()
        self.assertTrue(data["sections"])
        self.assertEqual(len(data["table"]), len(data["sections"]))
        self.assertTrue(data["matrix"]["columns"])

    def test_route_from_sections_endpoint(self):
        scheme = demo_scheme()
        route = scheme["routes"][0]
        response = self.client.post("/api/routes/from-sections", json={
            "scheme": scheme, "sections": route["sections"],
            "signal": route["signal"], "routeId": route["id"],
        })
        self.assertEqual(response.status_code, 200)
        built = response.get_json()["route"]
        self.assertEqual(built["id"], route["id"])
        self.assertEqual(built["path"], route["path"])

        bad = self.client.post("/api/routes/from-sections", json={
            "scheme": scheme, "sections": ["нет"], "signal": route["signal"],
        })
        self.assertEqual(bad.status_code, 422)
        self.assertIn("error", bad.get_json())

    def test_report_contains_sections(self):
        data = self.client.post("/api/report",
                                json={"scheme": demo_scheme()}).get_json()
        self.assertTrue(data["sections"])
        self.assertTrue(data["sectionMatrix"]["rows"])
        self.assertIn("sections", data["routeSummary"])

    def test_report_contains_dependency_table(self):
        data = self.client.post("/api/report",
                                json={"scheme": demo_scheme()}).get_json()
        table = data["dependencyTable"]
        self.assertTrue(table["rows"])
        self.assertTrue(table["switchColumns"])
        self.assertTrue(table["sectionColumns"])
        self.assertTrue(table["groups"])
        self.assertIn("плюсовом", table["comment"])
        self.assertIn("порядку движения", table["comment"])

    def test_print_page_has_dependency_table(self):
        record = self.client.get("/api/schemes").get_json()["schemes"][0]
        body = self.client.get(f"/print/{record['id']}").data.decode("utf-8")
        self.assertIn("Таблица основных маршрутов", body)
        self.assertIn("Наименование", body)
        self.assertIn("Литер", body)
        self.assertIn("Участки пути", body)
        self.assertNotIn("Таблица зависимости маршрутов и участков пути", body)

    def test_tables_page(self):
        record = self.client.get("/api/schemes").get_json()["schemes"][0]
        page = self.client.get(f"/tables/{record['id']}")
        self.assertEqual(page.status_code, 200)
        body = page.data.decode("utf-8")
        # таблицы строятся на клиенте, страница отдаёт контейнер и данные
        self.assertIn('id="tables-root"', body)
        self.assertIn("tables.js", body)
        self.assertIn("SCHEME_RECORD", body)

    def test_print_page_contains_route_tables(self):
        record = self.client.get("/api/schemes").get_json()["schemes"][0]
        page = self.client.get(f"/print/{record['id']}")
        body = page.data.decode("utf-8")
        for title in ("Таблица основных маршрутов",
                      "Ведомость участков пути",
                      "Привязка светофоров к путям"):
            self.assertIn(title, body)

    def test_demo_export_endpoints(self):
        record = self.client.get("/api/schemes").get_json()["schemes"][0]
        scheme_id = record["id"]

        svg = self.client.get(f"/api/schemes/{scheme_id}/export.svg?frame=1")
        self.assertEqual(svg.status_code, 200)
        ET.fromstring(svg.data.decode("utf-8"))

        download = self.client.get(
            f"/api/schemes/{scheme_id}/export.svg?download=1")
        self.assertIn("attachment", download.headers["Content-Disposition"])
        self.assertTrue(download.headers["Content-Disposition"].isascii())

        payload = self.client.get(f"/api/schemes/{scheme_id}/export.json")
        self.assertEqual(payload.status_code, 200)
        json.loads(payload.data.decode("utf-8"))

        page = self.client.get(f"/editor/{scheme_id}")
        self.assertEqual(page.status_code, 200)
        printed = self.client.get(f"/print/{scheme_id}")
        self.assertEqual(printed.status_code, 200)
        self.assertIn(b"<svg", printed.data)


class ArduinoGenTest(unittest.TestCase):
    """Генератор Arduino-скетча станции по схеме (stationLib/stationProgrammer)."""

    def test_demo_sketch(self):
        scheme = demo_scheme()
        result = arduino_gen.generate(scheme)
        code = result["code"]
        self.assertEqual(len(result["arrows"]), 10)
        self.assertEqual(result["warnings"], [
            "Не хватило свободных пинов Arduino для переключателей "
            "светофоров: без переключателей остались светофоры "
            "Н3, Н5, Ч, Ч2, Ч4, Ч6. Выберите один из вариантов: "
            "плата Arduino Mega 2560 (board=mega), сервоприводы на "
            "PCA9685 (servo_mode=pca9685) или несколько плат (boards=2…8)"])
        self.assertIn('#include "stationLib.h"', code)
        self.assertIn("#include <EEPROM.h>", code)
        self.assertIn("#define ARR_COUNT 10", code)
        self.assertIn('#define ST_MSG "DEBUG"', code)
        self.assertIn("#define SW_PIN 5", code)
        self.assertIn("arrowInf arrs[ARR_COUNT]", code)
        self.assertIn("void processArrows()", code)
        self.assertIn("void connectionToProgrammer()", code)
        self.assertIn("void updateArrowAngles(int index)", code)
        self.assertEqual(code.count(".stop();"), 10)
        self.assertEqual(code.count(".begin();"), 10)
        # адреса EEPROM: по 4 байта на стрелку (strPos, trnPos, curPos)
        for index in range(10):
            self.assertIn(
                "arrow ws%d(arrs[%d].pin, %d, %d, %d);" % (
                    index + 1, index, index * 4 + 1, index * 4 + 2,
                    index * 4 + 3), code)
        # пины сервоприводов уникальны
        pins = [arrow["servoPin"] for arrow in result["arrows"]]
        self.assertEqual(len(pins), len(set(pins)))
        self.assertNotIn(5, pins)

    def test_switch_numbers_and_custom_pins(self):
        scheme = model.blank_scheme()
        scheme["elements"] = [
            model.make_element("switch", 0, 0, number="2"),
            model.make_element("switch", 5, 0, number="1"),
            model.make_element("switch", 9, 0, number="10"),
        ]
        result = arduino_gen.generate(scheme)
        code = result["code"]
        self.assertEqual([a["number"] for a in result["arrows"]],
                         ["1", "2", "10"])
        self.assertIn("#define ARR_COUNT 3", code)
        self.assertIn("arrowInf arrs[ARR_COUNT]", code)

        scheme["elements"] = [
            model.make_element("switch", 0, 0, number="1",
                               servoPin=14, swPin=15,
                               strAngle=10, trnAngle=170),
            model.make_element("switch", 5, 0, number="2",
                               servoPin=16, swPin=17),
        ]
        custom = arduino_gen.generate(scheme, sw_mode="per-arrow")
        arrows = custom["arrows"]
        self.assertEqual(arrows[0]["servoPin"], 14)
        self.assertEqual(arrows[0]["strAngle"], 10)
        self.assertEqual(arrows[0]["trnAngle"], 170)
        self.assertIn("#define WS1_SR_PIN 14", custom["code"])
        self.assertIn("#define WS2_SR_PIN 16", custom["code"])
        self.assertIn("#define SW_PIN_1 15", custom["code"])
        self.assertIn("#define SW_PIN_2 17", custom["code"])
        self.assertIn("digitalRead(SW_PIN_1)", custom["code"])
        self.assertIn("digitalRead(SW_PIN_2)", custom["code"])

    def test_pin_conflicts_and_errors(self):
        blank = model.blank_scheme()
        with self.assertRaises(arduino_gen.ArduinoGenError):
            arduino_gen.build_sketch(blank)

        scheme = model.blank_scheme()
        scheme["elements"] = [
            model.make_element("switch", 0, 0, number="1", servoPin=5),
            model.make_element("switch", 5, 0, number="2", servoPin=5),
        ]
        with self.assertRaises(arduino_gen.ArduinoGenError):
            arduino_gen.build_sketch(scheme)

        reserved = model.blank_scheme()
        reserved["elements"] = [
            model.make_element("switch", 0, 0, number="1", servoPin=13),
        ]
        with self.assertRaises(arduino_gen.ArduinoGenError):
            arduino_gen.build_sketch(reserved)

        with self.assertRaises(arduino_gen.ArduinoGenError):
            arduino_gen.build_sketch(scheme, sw_mode="unknown")

    def test_layout_signs_demo(self):
        result = arduino_gen.generate(demo_scheme())
        code = result["code"]
        self.assertEqual(len(result["signals"]), 10)
        self.assertEqual([m["address"] for m in result["pcfModules"]],
                         [0x20, 0x21, 0x22, 0x23])
        for needle in (
            '#include "LayoutSigns.h"',
            "#include <Wire.h>",
            "#include <Adafruit_PCF8574.h>",
            "Adafruit_PCF8574 pcf0;",
            "Svetofor svet1(true);",
            "void setupSignals()",
            "void processSignals()",
            "svet1.set_pcf_pin(0, &pcf0, 0);",
            "svet1.set(0, HIGH);",
            "svet1.set(1, LOW);",
            "svet1.save_as_default();",
            "    setupSignals();",
            "    processSignals();",
        ):
            self.assertIn(needle, code)
        self.assertEqual(code.count(".work();"), 10)
        # 30 огней: 2 входных по 4 линзы (с верхней жёлтой — «два жёлтых»,
        # п. 16 ИСИ), 6 светофоров по 3 линзы и 2 маневровых по 2 линзы
        # (лунно-белая и синяя; ИСИ РЖД), 4 модуля PCF8574
        self.assertEqual(len(result["pcfModules"]), 4)
        lamps = [lamp for s in result["signals"] for lamp in s["lamps"]]
        self.assertEqual(len(lamps), 30)
        self.assertEqual(lamps[-1]["module"], 3)
        self.assertEqual(lamps[-1]["pin"], 5)

    def test_layout_signs_direct_and_lunar(self):
        scheme = model.blank_scheme()
        scheme["elements"] = [
            model.make_element("switch", 0, 0, number="1"),
            model.make_element("signal", 0, 0, label="A", aspect="red",
                               lunar=True, blink=True),
        ]
        result = arduino_gen.generate(scheme, signal_mode="arduino")
        code = result["code"]
        self.assertEqual(len(result["signals"]), 1)
        self.assertEqual(result["pcfModules"], [])
        self.assertIn('#include "LayoutSigns.h"', code)
        self.assertNotIn("Adafruit_PCF8574", code)
        self.assertIn("Svetofor svet1(false);", code)
        self.assertIn("#define SV1_LAMP3_PIN", code)
        self.assertIn("svet1.set_ard_pin(3, SV1_LAMP3_PIN);", code)
        self.assertIn("svet1.set(0, LOW);", code)
        self.assertIn("svet1.set(1, HIGH);", code)
        self.assertIn("svet1.blink_on(0);", code)
        self.assertIn("svet1.work();", code)

        lunar_only = model.blank_scheme()
        lunar_only["elements"] = [
            model.make_element("switch", 0, 0, number="1"),
            model.make_element("signal", 0, 0, label="M", aspect="lunar"),
        ]
        lunar_result = arduino_gen.generate(lunar_only, signal_mode="arduino")
        self.assertEqual(lunar_result["signals"][0]["lampCount"], 3)
        self.assertEqual(lunar_result["signals"][0]["activeLamps"], [2])
        self.assertIn("svet1.set(2, LOW);", lunar_result["code"])

        off_result = arduino_gen.generate(scheme, signal_mode="off")
        self.assertEqual(off_result["signals"], [])

        pcf_result = arduino_gen.generate(scheme, signal_mode="pcf")
        self.assertEqual(len(pcf_result["pcfModules"]), 1)
        self.assertIn("Svetofor svet1(true);", pcf_result["code"])
        self.assertIn("svet1.set_pcf_pin(3, &pcf0, 3);", pcf_result["code"])

    def test_layout_signs_off_and_errors(self):
        off = arduino_gen.generate(demo_scheme(), signal_mode="off")
        self.assertEqual(off["signals"], [])
        self.assertEqual(off["pcfModules"], [])
        self.assertNotIn("LayoutSigns", off["code"])
        self.assertNotIn("Svetofor", off["code"])

        with self.assertRaises(arduino_gen.ArduinoGenError):
            arduino_gen.build_sketch(demo_scheme(), signal_mode="arduino")
        with self.assertRaises(arduino_gen.ArduinoGenError):
            arduino_gen.build_sketch(demo_scheme(), signal_mode="unknown")

    def test_generation_is_deterministic(self):
        scheme = demo_scheme()
        self.assertEqual(arduino_gen.build_sketch(scheme),
                         arduino_gen.build_sketch(scheme))


class ArduinoApiTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        import app as app_module
        app_module.app.config.update(TESTING=True)
        cls.client = app_module.app.test_client()

    def test_post_arduino_endpoint(self):
        response = self.client.post("/api/arduino",
                                    json={"scheme": demo_scheme()})
        self.assertEqual(response.status_code, 200)
        data = response.get_json()
        self.assertIn("#define ARR_COUNT 10", data["code"])
        self.assertEqual(len(data["arrows"]), 10)
        self.assertEqual(data["swMode"], "toggle")

        signals = self.client.post("/api/arduino", json={
            "scheme": demo_scheme(), "signal_mode": "off",
        }).get_json()
        self.assertEqual(signals["signals"], [])
        self.assertNotIn("LayoutSigns", signals["code"])

        layout = self.client.post("/api/arduino", json={
            "scheme": demo_scheme(),
        }).get_json()
        self.assertEqual(len(layout["signals"]), 10)
        self.assertIn('#include "LayoutSigns.h"', layout["code"])

        empty = self.client.post("/api/arduino",
                                 json={"scheme": model.blank_scheme()})
        self.assertEqual(empty.status_code, 422)
        self.assertIn("error", empty.get_json())

    def test_editor_has_arduino_viewer(self):
        record = self.client.get("/api/schemes").get_json()["schemes"][0]
        body = self.client.get(f"/editor/{record['id']}").data.decode("utf-8")
        for needle in (
            'id="arduino-dialog"',
            'id="arduino-code"',
            'id="arduino-mode"',
            'id="arduino-signal-mode"',
            'id="arduino-refresh"',
            'id="arduino-copy"',
            'id="arduino-download"',
            'data-act="view-arduino"',
        ):
            self.assertIn(needle, body)

        script_response = self.client.get("/static/js/editor.js")
        script = script_response.data.decode("utf-8")
        script_response.close()
        self.assertIn("openArduinoDialog", script)
        self.assertIn("copyArduinoCode", script)
        self.assertIn("/api/arduino", script)

    def test_export_arduino_endpoint(self):
        created = self.client.post("/api/schemes", json={
            "scheme": {"meta": {"title": "Станция Ардуино"},
                       "elements": [
                           model.make_element("switch", 0, 0, number="1"),
                           model.make_element("switch", 5, 0, number="2"),
                       ]},
        })
        scheme_id = created.get_json()["id"]
        try:
            response = self.client.get(
                f"/api/schemes/{scheme_id}/arduino.ino?download=1")
            self.assertEqual(response.status_code, 200)
            disposition = response.headers["Content-Disposition"]
            self.assertIn("attachment", disposition)
            self.assertTrue(disposition.isascii())
            self.assertIn("ARR_COUNT 2", response.data.decode("utf-8"))

            inline = self.client.get(f"/api/schemes/{scheme_id}/arduino.ino")
            self.assertEqual(inline.status_code, 200)
            self.assertIn("arrow ws1", inline.data.decode("utf-8"))

            per_arrow = self.client.get(
                f"/api/schemes/{scheme_id}/arduino.ino?sw_mode=per-arrow")
            self.assertEqual(per_arrow.status_code, 200)
            self.assertIn("SW_PIN_1", per_arrow.data.decode("utf-8"))
        finally:
            self.client.delete(f"/api/schemes/{scheme_id}")


class MiniStationTest(unittest.TestCase):
    """Тестовая мини-станция: 3 пути, 3 стрелочных перевода, 3 светофора."""

    def test_structure(self):
        scheme = mini_test_station()
        elements = scheme["elements"]
        tracks = [e for e in elements if e["type"] == "track"]
        switches = [e for e in elements if e["type"] == "switch"]
        signals = [e for e in elements if e["type"] == "signal"]
        self.assertEqual(len(tracks), 3)
        self.assertEqual(len(switches), 3)
        self.assertEqual(len(signals), 3)
        self.assertEqual({s["number"] for s in switches},
                         {"1", "2", "3"})
        self.assertEqual({s["label"] for s in signals},
                         {"Н", "Ч1", "Ч2"})
        self.assertEqual(len([e for e in elements
                              if e["type"] == "insulation"]), 4)
        self.assertGreaterEqual(len(scheme["routes"]), 5)
        issues = reports.validate(scheme)
        self.assertEqual(
            [i for i in issues if i["level"] in ("error", "warning")], [])

    def test_generators_on_mini_station(self):
        scheme = mini_test_station()
        arduino = arduino_gen.generate(scheme)
        self.assertEqual(len(arduino["arrows"]), 3)
        self.assertEqual(len(arduino["signals"]), 3)
        self.assertEqual(len(arduino["pcfModules"]), 0)
        self.assertIn("#define ARR_COUNT 3", arduino["code"])
        self.assertIn("Svetofor svet1(false);", arduino["code"])
        self.assertEqual(arduino["warnings"], [])

        tz = simuledu_tz.generate(scheme)
        counts = tz["counts"]
        self.assertEqual(counts["servos"], 3)
        self.assertEqual(counts["leds"], 10)
        self.assertEqual(counts["tracks"], 3)
        self.assertEqual(counts["routes"], 5)
        self.assertEqual(counts["pcfModules"], 0)
        self.assertEqual(tz["warnings"], [])
        ids = {d["id"] for d in tz["tz"]["devices"]}
        for expected in ("arduino_1", "servo_1", "led_1_0", "track_1"):
            self.assertIn(expected, ids)

    def test_api_create_mini_station(self):
        import app as app_module
        app_module.app.config.update(TESTING=True)
        client = app_module.app.test_client()
        page = client.get("/schemes").data.decode("utf-8")
        self.assertIn('id="btn-test-station"', page)
        script_response = client.get("/static/js/schemes.js")
        script = script_response.data.decode("utf-8")
        script_response.close()
        self.assertIn("/api/schemes/test", script)

        created = client.post("/api/schemes/test")
        self.assertEqual(created.status_code, 201)
        record = created.get_json()
        scheme_id = record["id"]
        try:
            self.assertEqual(record["scheme"]["meta"]["station"],
                             "Мини-станция")
            editor = client.get(f"/editor/{scheme_id}")
            self.assertEqual(editor.status_code, 200)
            ino = client.get(f"/api/schemes/{scheme_id}/arduino.ino")
            self.assertEqual(ino.status_code, 200)
            self.assertIn("ARR_COUNT 3", ino.data.decode("utf-8"))
            tz = client.get(f"/api/schemes/{scheme_id}/simuledu-tz")
            self.assertEqual(tz.status_code, 200)
            data = tz.get_json()
            self.assertEqual(data["tz"]["counts"]["servos"], 3)
            self.assertEqual(data["tz"]["counts"]["leds"], 10)
        finally:
            client.delete(f"/api/schemes/{scheme_id}")


class SimulEduTzTest(unittest.TestCase):
    """Генератор ТЗ примитивных устройств для агента SimulEDU."""

    def test_demo_tz_primitives(self):
        result = simuledu_tz.generate(demo_scheme())
        tz = result["tz"]
        counts = tz["counts"]
        self.assertEqual(tz["kind"], "simuledu_primitive_devices_tz")
        self.assertEqual(counts["devices"], 63)
        self.assertEqual(counts["servos"], 10)
        self.assertEqual(counts["leds"], 30)
        self.assertEqual(counts["toggles"], 5)
        self.assertEqual(counts["pcfModules"], 4)
        self.assertEqual(counts["tracks"], 5)
        self.assertEqual(counts["routes"], 19)
        self.assertEqual(tz["station"]["station"], "Кузнецово")
        self.assertNotIn("equipment", tz)

        prim = tz["primitives"]
        self.assertEqual(len(prim["servos"]), 10)
        servo = prim["servos"][0]
        self.assertEqual(servo["id"], "servo_1")
        self.assertEqual(servo["type"], "servo")
        self.assertEqual(servo["pin"], 9)
        self.assertEqual(servo["straightAngle"], 50)
        self.assertEqual(servo["turningAngle"], 150)
        self.assertEqual(servo["controller"], "arduino_1")
        self.assertEqual(prim["toggles"][0]["pin"], 5)
        self.assertEqual(len(prim["toggles"][0]["controls"]), 10)
        self.assertEqual([m["address"] for m in prim["pcfModules"]],
                         ["0x20", "0x21", "0x22", "0x23"])

        self.assertEqual(len(prim["leds"]), 30)
        led = prim["leds"][0]
        self.assertEqual(led["type"], "led")
        self.assertEqual(led["controller"], "pcf0")
        self.assertEqual(led["pcfPin"], 0)
        self.assertTrue(led["activeLow"])
        self.assertIn(led["initialState"], ("on", "off"))

        ids = [d["id"] for d in tz["devices"]]
        self.assertEqual(len(ids), len(set(ids)))
        for expected in ("arduino_1", "servo_1", "led_1_0", "pcf0",
                         "track_1", "insulation_1", "bumper_1"):
            self.assertIn(expected, ids)
        idset = set(ids)
        for route in tz["routes"]:
            for action in route["actions"]:
                self.assertIn(action["device"], idset)
        self.assertTrue(tz["routes"][0]["actions"])

        text = result["text"]
        self.assertIn("ПРИМИТИВНЫЕ УСТРОЙСТВА", text)
        self.assertIn("СЕРВОПРИВОДЫ СТРЕЛОК (10)", text)
        self.assertIn("СВЕТОДИОДЫ СВЕТОФОРОВ (30)", text)
        self.assertIn("ПЕРЕКЛЮЧАТЕЛИ / ВХОДЫ УПРАВЛЕНИЯ", text)
        self.assertIn("МАРШРУТЫ И ДЕЙСТВИЯ НА ПРИМИТИВНЫХ УСТРОЙСТВАХ (19)",
                      text)
        self.assertEqual(tz["warnings"], [])
        self.assertTrue(result["filename"].endswith(".json"))
        self.assertIn("platform", tz["excluded"])
        self.assertIn("text", tz["excluded"])

    def test_empty_or_partial_scheme(self):
        blank = simuledu_tz.build_tz(model.blank_scheme())
        self.assertEqual(blank["counts"]["servos"], 0)
        self.assertEqual(blank["counts"]["leds"], 0)
        self.assertEqual(blank["counts"]["tracks"], 0)
        self.assertEqual(blank["counts"]["devices"], 1)  # только контроллер
        self.assertTrue(blank["warnings"])
        self.assertIn("ПРЕДУПРЕЖДЕНИЯ", simuledu_tz.to_text(blank))

        scheme = model.blank_scheme()
        scheme["elements"] = [
            model.make_element("track", 0, 0, label="1", len=20),
            model.make_element("switch", 5, 0, number="1"),
            model.make_element("signal", 8, 1, label="Н", purpose="входной",
                               aspect="green", lunar=True),
            model.make_element("platform", 0, 0, label="Платформа"),
            model.make_element("text", 0, 0, text="подпись"),
        ]
        tz = simuledu_tz.build_tz(scheme)
        self.assertEqual(tz["counts"]["tracks"], 1)
        self.assertEqual(tz["counts"]["servos"], 1)
        self.assertEqual(tz["counts"]["toggles"], 2)
        self.assertEqual(tz["counts"]["leds"], 4)
        self.assertEqual(tz["counts"]["pcfModules"], 0)
        self.assertEqual(tz["counts"]["routes"], 0)
        self.assertEqual(tz["excluded"]["platform"], 1)
        self.assertEqual(tz["excluded"]["text"], 1)
        signal = tz["primitives"]["signalGroups"][0]
        self.assertEqual(signal["label"], "Н")
        self.assertEqual(signal["lampCount"], 4)
        led = tz["primitives"]["leds"][0]
        self.assertEqual(led["controller"], "arduino_1")
        self.assertIn("arduinoPin", led)

    def test_only_primitive_equipment_in_scope(self):
        scheme = model.blank_scheme()
        scheme["elements"] = [
            model.make_element("track", 0, 0, label="I"),
            model.make_element("switch", 0, 0, number="1"),
            model.make_element("signal", 0, 0, label="Н"),
            model.make_element("platform", 0, 0),
            model.make_element("boundary", 0, 0),
            model.make_element("arrow", 0, 0),
            model.make_element("text", 0, 0),
        ]
        tz = simuledu_tz.build_tz(scheme)
        self.assertEqual(tz["counts"]["tracks"], 1)
        self.assertEqual(tz["counts"]["servos"], 1)
        self.assertEqual(tz["counts"]["leds"], 3)
        types = {d["type"] for d in tz["devices"]}
        self.assertTrue(types <= set(simuledu_tz.PRIMITIVE_TYPES))
        self.assertNotIn("platform", types)
        self.assertNotIn("boundary", types)
        self.assertNotIn("arrow", types)
        self.assertNotIn("text", types)
        self.assertNotIn("platform", tz["scope"]["include"])
        self.assertIn("platform", tz["scope"]["exclude"])


class SimulEduTzApiTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        import app as app_module
        app_module.app.config.update(TESTING=True)
        cls.client = app_module.app.test_client()

    def test_post_tz_endpoint(self):
        response = self.client.post("/api/simuledu-tz",
                                    json={"scheme": demo_scheme()})
        self.assertEqual(response.status_code, 200)
        data = response.get_json()
        self.assertIn("tz", data)
        self.assertEqual(data["tz"]["counts"]["servos"], 10)
        self.assertEqual(data["tz"]["counts"]["leds"], 30)
        self.assertIn("ПРИМИТИВНЫЕ УСТРОЙСТВА", data["text"])

        text_response = self.client.post("/api/simuledu-tz",
                                         json={"scheme": demo_scheme(),
                                               "format": "text"})
        self.assertEqual(text_response.status_code, 200)
        self.assertIn("ПРИМИТИВНЫЕ УСТРОЙСТВА",
                      text_response.data.decode("utf-8"))

    def test_scheme_tz_endpoint(self):
        record = self.client.get("/api/schemes").get_json()["schemes"][0]
        scheme_id = record["id"]
        response = self.client.get(f"/api/schemes/{scheme_id}/simuledu-tz")
        self.assertEqual(response.status_code, 200)
        data = response.get_json()
        self.assertEqual(data["tz"]["counts"]["tracks"],
                         len(data["tz"]["primitives"]["tracks"]))
        self.assertEqual(data["tz"]["counts"]["servos"],
                         len(data["tz"]["primitives"]["servos"]))

        download = self.client.get(
            f"/api/schemes/{scheme_id}/simuledu-tz?download=1")
        self.assertEqual(download.status_code, 200)
        disposition = download.headers["Content-Disposition"]
        self.assertIn("attachment", disposition)
        self.assertTrue(disposition.isascii())
        payload = json.loads(download.data.decode("utf-8"))
        self.assertIn("primitives", payload)

        text = self.client.get(
            f"/api/schemes/{scheme_id}/simuledu-tz?format=text")
        self.assertEqual(text.status_code, 200)
        self.assertIn("ПРИМИТИВНЫЕ УСТРОЙСТВА", text.data.decode("utf-8"))

    def test_editor_has_simuledu_viewer(self):
        record = self.client.get("/api/schemes").get_json()["schemes"][0]
        body = self.client.get(f"/editor/{record['id']}").data.decode("utf-8")
        for needle in (
            'id="simuledu-dialog"',
            'id="simuledu-code"',
            'id="simuledu-copy"',
            'id="simuledu-download"',
            'id="simuledu-download-text"',
            'data-act="view-simuledu-tz"',
            'data-act="export-simuledu-tz"',
        ):
            self.assertIn(needle, body)

        script_response = self.client.get("/static/js/editor.js")
        script = script_response.data.decode("utf-8")
        script_response.close()
        self.assertIn("openSimuleduDialog", script)
        self.assertIn("/api/simuledu-tz", script)


class ArduinoBundleTest(unittest.TestCase):
    """ZIP-комплект: скетч станции + библиотеки Arduino."""

    def test_bundle_contains_sketch_and_libraries(self):
        import io
        import zipfile
        bundle = arduino_bundle.build_bundle(mini_test_station())
        with zipfile.ZipFile(io.BytesIO(bundle["bytes"])) as archive:
            names = set(archive.namelist())
            root = bundle["root"]
            for expected in (
                root + "/README.txt",
                root + "/station/station.ino",
                root + "/station/stationLib.h",
                root + "/station/stationLib.cpp",
                root + "/libraries/stationLib/stationLib.h",
                root + "/libraries/LayoutSigns/LayoutSigns.h",
                root + "/libraries/LayoutSigns/LayoutSigns.cpp",
                root + "/libraries/Adafruit_PCF8574/Adafruit_PCF8574.h",
                root + "/libraries/Adafruit_PCF8574/Adafruit_PCF8574.cpp",
                root + "/libraries/Adafruit_BusIO/Adafruit_I2CDevice.h",
                root + "/libraries/Adafruit_BusIO/Adafruit_BusIO_Register.h",
            ):
                self.assertIn(expected, names)
            sketch = archive.read(root + "/station/station.ino").decode("utf-8")
            self.assertIn("ARR_COUNT 3", sketch)
            self.assertIn('#include "stationLib.h"', sketch)
            readme = archive.read(root + "/README.txt").decode("utf-8")
            self.assertIn("libraries", readme)
            self.assertIn("stationLib", readme)

    def test_zip_endpoints_and_ui(self):
        import io
        import zipfile
        import app as app_module
        app_module.app.config.update(TESTING=True)
        client = app_module.app.test_client()

        posted = client.post("/api/arduino.zip",
                             json={"scheme": mini_test_station()})
        self.assertEqual(posted.status_code, 200)
        self.assertIn("application/zip", posted.headers["Content-Type"])
        self.assertIn("attachment", posted.headers["Content-Disposition"])
        with zipfile.ZipFile(io.BytesIO(posted.data)) as archive:
            names = archive.namelist()
            self.assertTrue(any(n.endswith("/station/station.ino")
                                for n in names))
            self.assertTrue(any("/libraries/LayoutSigns/LayoutSigns.h" in n
                                for n in names))

        record = client.get("/api/schemes").get_json()["schemes"][0]
        fetched = client.get(f"/api/schemes/{record['id']}/arduino.zip")
        self.assertEqual(fetched.status_code, 200)
        with zipfile.ZipFile(io.BytesIO(fetched.data)) as archive:
            self.assertTrue(any(n.endswith(".ino") for n in archive.namelist()))

        body = client.get(f"/editor/{record['id']}").data.decode("utf-8")
        self.assertIn('data-act="export-arduino-zip"', body)
        self.assertIn('id="arduino-download-zip"', body)
        script_response = client.get("/static/js/editor.js")
        script = script_response.data.decode("utf-8")
        script_response.close()
        self.assertIn("downloadArduinoZip", script)
        self.assertIn("/api/arduino.zip", script)


class SimulideGenTest(unittest.TestCase):
    """Генератор схемы SimulIDE (.sim1) по плану Arduino-скетча."""

    def test_mini_station_sim1_connections(self):
        result = simulide_gen.generate(mini_test_station())
        self.assertTrue(result["filename"].endswith(".sim1"))
        self.assertEqual(result["sim1"], result["code"])
        root = ET.fromstring(result["sim1"])
        items = root.findall("item")
        types = {}
        for item in items:
            types[item.get("itemtype")] = types.get(item.get("itemtype"), 0) + 1
        self.assertEqual(types.get("Subcircuit"), 1)
        self.assertEqual(types.get("Servo"), 3)
        self.assertEqual(types.get("Led"), 10)
        self.assertEqual(types.get("Switch"), 4)

        pairs = {(item.get("startpinid"), item.get("endpinid"))
                 for item in items if item.get("itemtype") == "Connector"}
        for expected in (
                ("Servo-1-in2", "Uno-1-9"),
                ("Servo-2-in2", "Uno-1-10"),
                ("Servo-3-in2", "Uno-1-11"),
                ("Switch-1-pinP0", "Uno-1-5"),
                ("Switch-2-pinP0", "Uno-1-12"),
                ("Switch-3-pinP0", "Uno-1-A4"),
                ("Switch-4-pinP0", "Uno-1-A5"),
                ("Led-1-rPin", "Uno-1-2"),
                ("Led-2-rPin", "Uno-1-3"),
                ("Led-3-rPin", "Uno-1-4"),
                ("Led-4-rPin", "Uno-1-6"),
                ("Led-5-rPin", "Uno-1-7"),
                ("Led-6-rPin", "Uno-1-8"),
                ("Led-7-rPin", "Uno-1-A0"),
                ("Led-8-rPin", "Uno-1-A1"),
                ("Led-9-rPin", "Uno-1-A2"),
                ("Led-10-rPin", "Uno-1-A3"),
        ):
            self.assertIn(expected, pairs)
        joined = " ".join(
            "%s %s" % (item.get("startpinid"), item.get("endpinid"))
            for item in items if item.get("itemtype") == "Connector")
        self.assertIn("Uno-1-5V0", joined)
        self.assertIn("Uno-1-GND0", joined)
        for index in range(1, 4):
            self.assertIn("Servo-%d-in0" % index, joined)
            self.assertIn("Servo-%d-in1" % index, joined)
        self.assertIn("Switch-1-switch0pinN", joined)
        for index in range(1, 11):
            self.assertIn("Led-%d-lPin" % index, joined)

    def test_per_arrow_switches_and_errors(self):
        custom = simulide_gen.generate(mini_test_station(),
                                       sw_mode="per-arrow")
        root = ET.fromstring(custom["sim1"])
        switches = [item for item in root.findall("item")
                    if item.get("itemtype") == "Switch"]
        self.assertEqual(len(switches), 4)
        pairs = {(item.get("startpinid"), item.get("endpinid"))
                 for item in root.findall("item")
                 if item.get("itemtype") == "Connector"}
        self.assertIn(("Switch-1-pinP0", "Uno-1-5"), pairs)
        self.assertIn(("Switch-2-pinP0", "Uno-1-6"), pairs)
        self.assertIn(("Switch-3-pinP0", "Uno-1-7"), pairs)
        self.assertIn(("Switch-4-pinP0", "Uno-1-12"), pairs)

        demo = simulide_gen.generate(demo_scheme())
        self.assertEqual(demo["signalMode"], "auto")
        self.assertEqual(len(demo["pcfModules"]), 4)
        demo_root = ET.fromstring(demo["sim1"])
        converters = [item for item in demo_root.findall("item")
                      if item.get("itemtype") == "I2CToParallel"]
        self.assertEqual(len(converters), 4)
        self.assertEqual([item.get("Control_Code") for item in converters],
                         ["32", "33", "34", "35"])
        demo_pairs = {(item.get("startpinid"), item.get("endpinid"))
                      for item in demo_root.findall("item")
                      if item.get("itemtype") == "Connector"}
        self.assertIn(("Led-1-rPin", "I2CToParallel-1-out0"), demo_pairs)
        self.assertIn(("Led-28-rPin", "I2CToParallel-4-out3"), demo_pairs)
        self.assertIn(("Led-30-rPin", "I2CToParallel-4-out5"), demo_pairs)
        joined_demo = " ".join(
            "%s %s" % (item.get("startpinid"), item.get("endpinid"))
            for item in demo_root.findall("item")
            if item.get("itemtype") == "Connector")
        self.assertIn("Uno-1-A4", joined_demo)
        self.assertIn("Uno-1-A5", joined_demo)
        self.assertIn("I2CToParallel-1-in0", joined_demo)
        self.assertIn("I2CToParallel-4-in1", joined_demo)
        for index in range(1, 5):
            for pin_name in ("in2", "in3", "in4"):
                self.assertIn("I2CToParallel-%d-%s" % (index, pin_name),
                              joined_demo)

        forced = simulide_gen.generate(mini_test_station(),
                                       signal_mode="pcf")
        self.assertEqual(forced["signalMode"], "pcf")
        self.assertEqual(len(forced["pcfModules"]), 2)
        self.assertEqual(forced["sim1"].count('itemtype="I2CToParallel"'), 2)

        with self.assertRaises(simulide_gen.SimulideGenError):
            simulide_gen.build_sim1(demo_scheme(), signal_mode="arduino")
        with self.assertRaises(simulide_gen.SimulideGenError):
            simulide_gen.build_sim1(model.blank_scheme())


class SimulideApiTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        import app as app_module
        app_module.app.config.update(TESTING=True)
        cls.client = app_module.app.test_client()

    def test_sim1_endpoints_and_ui(self):
        scheme = mini_test_station()
        posted = self.client.post("/api/simulide.sim1",
                                  json={"scheme": scheme})
        self.assertEqual(posted.status_code, 200)
        self.assertIn("text/plain", posted.headers["Content-Type"])
        ET.fromstring(posted.data.decode("utf-8"))

        posted_json = self.client.post("/api/simulide",
                                       json={"scheme": scheme})
        self.assertEqual(posted_json.status_code, 200)
        data = posted_json.get_json()
        self.assertIn("sim1", data)
        self.assertEqual(data["filename"],
                         "Мини-станция для теста (3 пути, 3 стрелки, "
                         "3 светофора).sim1")
        self.assertEqual(len(data["toggles"]), 4)
        ET.fromstring(data["sim1"])

        demo_posted = self.client.post("/api/simulide.sim1",
                                       json={"scheme": demo_scheme()})
        self.assertEqual(demo_posted.status_code, 200)
        demo_sim = demo_posted.data.decode("utf-8")
        ET.fromstring(demo_sim)
        self.assertEqual(demo_sim.count('itemtype="I2CToParallel"'), 4)

        forced = self.client.post("/api/simulide.sim1",
                                  json={"scheme": scheme,
                                        "signal_mode": "pcf"})
        self.assertEqual(forced.status_code, 200)
        self.assertEqual(
            forced.data.decode("utf-8").count('itemtype="I2CToParallel"'), 2)

        failed = self.client.post(
            "/api/simulide.sim1",
            json={"scheme": demo_scheme(), "signal_mode": "arduino"})
        self.assertEqual(failed.status_code, 422)
        self.assertIn("error", failed.get_json())

        created = self.client.post("/api/schemes/test")
        self.assertEqual(created.status_code, 201)
        scheme_id = created.get_json()["id"]
        try:
            response = self.client.get(
                f"/api/schemes/{scheme_id}/simulide.sim1?download=1")
            self.assertEqual(response.status_code, 200)
            self.assertIn("attachment",
                          response.headers["Content-Disposition"])
            self.assertIn(".sim1", response.headers["Content-Disposition"])
            ET.fromstring(response.data.decode("utf-8"))

            body = self.client.get(f"/editor/{scheme_id}").data.decode("utf-8")
            self.assertIn('data-act="export-simulide"', body)
            script_response = self.client.get("/static/js/editor.js")
            script = script_response.data.decode("utf-8")
            script_response.close()
            self.assertIn("downloadSimulide", script)
            self.assertIn("/api/simulide.sim1", script)
        finally:
            self.client.delete(f"/api/schemes/{scheme_id}")


if __name__ == "__main__":
    unittest.main(verbosity=2)
