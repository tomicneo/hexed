pub struct Person {
    pub name: String,
    pub health: i32,
}

pub struct World {
    pub title: String,
    pub people: Vec<Person>,
}

impl World {
    pub fn new(title: &str) -> Self {
        World { title: title.to_string(), people: vec![] }
    }
    pub fn add(&mut self, name: &str, health: i32) {
        self.people.push(Person { name: name.to_string(), health }); // @push
    }
}
