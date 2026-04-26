extern crate rustatlas;

use rustatlas::math::randomnumbers::{
    pseudorandom::{GaussianAdapter, PseudoRandomRng},
    sobol::SobolRng,
    traits::{GaussianRng, UniformRng},
};

mod common;
use crate::common::common::print_separator;

fn print_title(title: &str) {
    print_separator();
    println!("{}", title);
    print_separator();
}

fn stats(samples: &[f64]) -> (f64, f64) {
    let n = samples.len() as f64;
    let mean = samples.iter().sum::<f64>() / n;
    let variance = samples.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0);
    (mean, variance)
}

// Demonstrates pseudo-random uniform generation with reproducibility via seed.
fn pseudo_random_uniform() {
    print_title("Pseudo-Random Uniform — PseudoRandomRng");

    let n = 8;
    let mut rng = PseudoRandomRng::with_seed(42);
    let samples = rng.next_uniform_sequence(n);

    println!("First {} uniform samples (seed=42):", n);
    for (i, u) in samples.iter().enumerate() {
        println!("  u[{}] = {:.6}", i, u);
    }

    // Reproducibility: same seed → same sequence
    let mut rng2 = PseudoRandomRng::with_seed(42);
    let samples2 = rng2.next_uniform_sequence(n);
    let reproducible = samples == samples2;
    println!("Reproducible with same seed: {}", reproducible);

    // Statistics over a large sample
    let n_large = 100_000;
    let mut rng3 = PseudoRandomRng::with_seed(0);
    let large = rng3.next_uniform_sequence(n_large);
    let (mean, var) = stats(&large);
    println!(
        "Stats over {} samples — mean: {:.5} (expected 0.5), variance: {:.5} (expected 0.0833)",
        n_large, mean, var
    );
}

// Demonstrates quasi-random Sobol generation and its superior uniformity.
fn sobol_uniform() {
    print_title("Quasi-Random Uniform — SobolRng (1D)");

    let n = 8;
    let mut sobol = SobolRng::new(1).unwrap();
    let samples = sobol.next_uniform_sequence(n);

    println!("First {} Sobol samples (1D):", n);
    for (i, u) in samples.iter().enumerate() {
        println!("  u[{}] = {:.6}", i, u);
    }

    // Compare convergence to 0.5 with pseudo-random
    let n_compare = 1024;
    let mut pseudo = PseudoRandomRng::with_seed(42);
    let pseudo_mean = pseudo.next_uniform_sequence(n_compare).iter().sum::<f64>() / n_compare as f64;

    let mut sobol2 = SobolRng::new(1).unwrap();
    let sobol_mean = sobol2.next_uniform_sequence(n_compare).iter().sum::<f64>() / n_compare as f64;

    println!(
        "\nConvergence to 0.5 with {} samples:",
        n_compare
    );
    println!("  Pseudo-random mean: {:.6} (error: {:.6})", pseudo_mean, (pseudo_mean - 0.5).abs());
    println!("  Sobol mean:         {:.6} (error: {:.6})", sobol_mean, (sobol_mean - 0.5).abs());
    println!("  → Sobol converges faster due to lower discrepancy");
}

fn print_grid(points: &[(f64, f64)], cols: usize, rows: usize, title: &str) {
    // grid[row][col] = number of points in that cell
    // row 0 = top (y close to 1), row (rows-1) = bottom (y close to 0)
    let mut grid = vec![vec![0u32; cols]; rows];
    for &(x, y) in points {
        let col = ((x * cols as f64) as usize).min(cols - 1);
        let row = (rows - 1) - ((y * rows as f64) as usize).min(rows - 1);
        grid[row][col] += 1;
    }

    println!("  {} ({} points, {}x{} grid)", title, points.len(), cols, rows);
    let border = format!("  +{}+", "-".repeat(cols * 2));
    println!("{}", border);
    for row in &grid {
        print!("  |");
        for &count in row {
            let ch = match count {
                0 => " .",
                1 => " o",
                2 => " O",
                _ => " #",
            };
            print!("{}", ch);
        }
        println!("|");
    }
    println!("{}", border);
    println!("  legend: . empty  o 1 point  O 2 points  # 3+");
}

// Demonstrates multi-dimensional Sobol points.
fn sobol_multidimensional() {
    print_title("Quasi-Random — SobolRng (2D points)");

    let cols = 40;
    let rows = 20;
    let n = 256;

    // Sobol
    let mut sobol = SobolRng::new(2).unwrap();
    let sobol_points: Vec<(f64, f64)> = (0..n).map(|_| {
        let p = sobol.next_point();
        (p[0], p[1])
    }).collect();
    print_grid(&sobol_points, cols, rows, "Sobol");

    println!();

    // Pseudo-random for comparison
    let mut pseudo = PseudoRandomRng::with_seed(42);
    let pseudo_points: Vec<(f64, f64)> = (0..n).map(|_| {
        (pseudo.next_uniform(), pseudo.next_uniform())
    }).collect();
    print_grid(&pseudo_points, cols, rows, "Pseudo-random");

    println!("  → Sobol fills the space more uniformly (fewer empty cells)");
}

// Demonstrates Gaussian generation via GaussianAdapter wrapping both generators.
fn gaussian_generation() {
    print_title("Gaussian N(0,1) — GaussianAdapter");

    let n = 8;

    // Pseudo-random Gaussian
    let mut pseudo_gaussian = PseudoRandomRng::with_seed(42);
    println!("Pseudo-random N(0,1) samples (seed=42):");
    for i in 0..n {
        println!("  z[{}] = {:.6}", i, pseudo_gaussian.next_gaussian());
    }

    // Quasi-random Gaussian via Sobol + inverse CDF
    let sobol = SobolRng::new(1).unwrap();
    let mut sobol_gaussian = GaussianAdapter::new(sobol);
    println!("\nSobol-based N(0,1) samples (via inverse CDF):");
    for i in 0..n {
        println!("  z[{}] = {:.6}", i, sobol_gaussian.next_gaussian());
    }

    // Statistics comparison
    let n_large = 100_000;

    let mut pseudo = PseudoRandomRng::with_seed(0);
    let pseudo_samples = pseudo.next_gaussian_sequence(n_large);
    let (pseudo_mean, pseudo_var) = stats(&pseudo_samples);

    let sobol2 = SobolRng::new(1).unwrap();
    let mut sobol_g = GaussianAdapter::new(sobol2);
    let sobol_samples = sobol_g.next_gaussian_sequence(n_large);
    let (sobol_mean, sobol_var) = stats(&sobol_samples);

    println!(
        "\nStats over {} samples (expected: mean=0, variance=1):",
        n_large
    );
    println!(
        "  Pseudo-random — mean: {:+.5}, variance: {:.5}",
        pseudo_mean, pseudo_var
    );
    println!(
        "  Sobol-based   — mean: {:+.5}, variance: {:.5}",
        sobol_mean, sobol_var
    );
}

fn main() {
    pseudo_random_uniform();
    println!();
    sobol_uniform();
    println!();
    sobol_multidimensional();
    println!();
    gaussian_generation();
    println!();
    print_separator();
    println!("All generators implement UniformRng / GaussianRng traits.");
    println!("Swap PseudoRandomRng <-> SobolRng without changing model code.");
    print_separator();
}
