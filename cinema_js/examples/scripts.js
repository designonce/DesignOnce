// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A golf script in the viewer's kernel; the slider calls one of its exports.
import { createViewer } from './cinema.js';

const viewer = createViewer(document.querySelector('#viewer'));
const bracket = await viewer.run('./model.js', { name: 'bracket' });
const slider = document.querySelector('#thickness');

slider.oninput = () => bracket.setThickness(Number(slider.value));
bracket.model.findAll('bolt').style({ color: '#4a7' });
